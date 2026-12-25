//! A subagent's transcript as a page of the side panel (side_panel::subagents) and a pane (agent_pane) show it: read
//! from its chat's host as a chat's is (client_core::side_panel::work::Subagents), its newest first and kept in sight
//! till it's scrolled up, the pages before it read as it's scrolled up to them.

use std::{
    rc::Rc,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use client_core::{
    connection::Error,
    history::ChatBlock,
    network::Network,
    side_panel::work::{self, AgentPage, Subagents},
    state::HostItem,
};
use frontend_gpui::chat_find::{ChatFind, Scroller};
use gpui::{Context, Entity, IntoElement, List, ListAlignment, ListState, Styled, Window, list, px};

use super::{
    Shell, md_links, showing, view::{self, Metrics, column, transcript_item}, wells,
};

/// Whose it is.
#[derive(Clone)]
pub(super) enum Place {
    /// The Subagents page's, of that chat.
    Page(HostItem),
    /// A pane's.
    Pane(u32),
}

pub(super) struct AgentTalk {
    pub files: Subagents,
    /// Its transcript held on to while it's shown here.
    showing: Option<showing::Showing>,
    pub fetching: bool,
    /// How many reads have failed since one came, and when to ask again.
    failed: u32,
    again: Option<Instant>,
    /// When the page before what's held last failed to come.
    older_failed: Option<Instant>,
    shown: Rc<Vec<Arc<ChatBlock>>>,
    keys: Rc<Vec<usize>>,
    pub list: ListState,
    /// What's shown hasn't been laid out since it changed.
    unmeasured: bool,
}

impl Default for AgentTalk {
    fn default() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(800.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        Self {
            files: Subagents::default(),
            showing: None,
            fetching: false,
            failed: 0,
            again: None,
            older_failed: None,
            shown: Rc::default(),
            keys: Rc::default(),
            list,
            unmeasured: false,
        }
    }
}

/// How long till a read that failed is asked for again, failed others having before it.
fn again_in(failed: u32) -> Duration {
    Duration::from_secs(2 << failed.min(4))
}

impl AgentTalk {
    /// The subagent shown. None: none is. (It locks the network: not inside Network::read.)
    pub fn show(&mut self, agent: Option<AgentPage>, network: &Network) {
        self.files.show(agent);
        self.hold(network);
    }

    /// Its transcript held on to, and the last one let go of.
    fn hold(&mut self, network: &Network) {
        if self.showing.as_ref().map(|s| &s.chat) != self.files.item() {
            self.showing = self.files.item().map(|item| showing::Showing::new(item.clone(), network));
            self.older_failed = None;
            (self.shown, self.keys) = Default::default();
            self.list.reset(0);
            self.list.set_follow_mode(gpui::FollowMode::Tail);
        }
    }

    /// The rows made what's drawn now, if that's changed.
    fn reshape(&mut self) {
        let Some(rebuilt) = self.files.changed() else { return };
        let new = self.files.blocks().to_vec();
        let reshape = || wells::reshape_rows(&self.list, &self.shown, &new);
        if rebuilt { wells::keep_in_sight(&self.list, reshape) } else { reshape() }
        self.keys = Rc::new(view::block_keys(&new));
        self.shown = Rc::new(new);
        self.unmeasured = true;
    }
}

impl Shell {
    /// What's come of the transcript at place taken in: what's longer to read, apart from the window.
    fn agent_talk_take_in(&mut self, place: &Place, cx: &mut Context<Self>) {
        let network = self.network.clone();
        let Some(talk) = self.agent_talk(place) else { return };
        let reading = talk.files.read(&network);
        talk.reshape();
        let Some(reading) = reading else { return };
        let place = place.clone();
        cx.spawn(async move |weak, cx| {
            let read = cx.background_executor().spawn(async move { reading.run() }).await;
            let _ = weak.update(cx, |this, cx| {
                if let Some(talk) = this.agent_talk(&place) {
                    talk.files.come(read);
                    this.agent_talk_take_in(&place, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn agent_talk(&mut self, place: &Place) -> Option<&mut AgentTalk> {
        match place {
            Place::Page(chat) => Some(&mut self.side.lists.chats.get_mut(chat)?.subagents),
            Place::Pane(n) => Some(&mut self.quad.as_mut()?.agents.get_mut(n)?.talk),
        }
    }

    /// What's new of the chat's subagents' files asked of its host, if anything is and it's not being asked already
    /// (stamp: its listing's), and what's come taken in.
    pub(super) fn agent_talk_read(&mut self, place: Place, chat: &HostItem, stamp: Option<String>, cx: &mut Context<Self>) {
        let network = self.network.clone();
        let client = network.client(&chat.host);
        let Some(talk) = self.agent_talk(&place) else { return };
        let idle = !talk.fetching && talk.again.is_none_or(|at| Instant::now() >= at);
        let ask = client.filter(|_| idle).and_then(|client| Some((client, talk.files.ask(chat, stamp.as_deref())?)));
        talk.hold(&network);
        talk.fetching |= ask.is_some();
        let lifetime = talk.showing.as_ref().map_or_else(Weak::new, |s| s.lifetime());
        self.agent_talk_take_in(&place, cx);
        let Some((client, ask)) = ask else { return };
        let chat = chat.clone();
        let task = self.runtime.spawn(async move { work::fetch_subagents(&network, &client, &chat, ask, &lifetime).await });
        cx.spawn(async move |weak, cx| {
            let got = task.await;
            let _ = weak.update(cx, |this, cx| this.agent_talk_came(place, got.unwrap_or(Err(Error::Closed)), cx));
        })
        .detach();
    }

    fn agent_talk_came(&mut self, place: Place, got: Result<work::SubagentsGot, Error>, cx: &mut Context<Self>) {
        let network = self.network.clone();
        let Some(talk) = self.agent_talk(&place) else { return };
        talk.fetching = false;
        match got {
            Ok(got) => {
                (talk.again, talk.failed) = (None, 0);
                talk.files.take(&network, got);
                if let Place::Page(chat) = &place
                    && let Some(chat) = self.side.lists.chats.get_mut(chat)
                {
                    chat.lists.work.take_subagents(&chat.subagents.files);
                }
                self.agent_talk_take_in(&place, cx);
                self.agent_panes_read(cx);
            }
            // (it won't: asked again only once there's more)
            Err(Error::Refused { .. }) => (talk.again, talk.failed) = (None, talk.failed + 1),
            // (its host lost on the way: asked again in a while)
            Err(_) => {
                let wait = again_in(talk.failed);
                (talk.again, talk.failed) = (Some(Instant::now() + wait), talk.failed + 1);
                talk.files.unasked();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = weak.update(cx, |this, cx| {
                        this.agent_panes_read(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// The page before what's held asked for, once per place; one that fails, again 5 s on.
    fn agent_talk_older(&mut self, place: &Place, find: Option<&Entity<ChatFind>>, cx: &mut Context<Self>) {
        let network = self.network.clone();
        let Some(talk) = self.agent_talk(place) else { return };
        let client = talk.files.item().and_then(|item| network.client(&item.host));
        let failed = client.is_none() || talk.older_failed.is_some_and(|at| at.elapsed() < Duration::from_secs(5));
        let ask = client.filter(|_| !failed).and_then(|client| Some((client, talk.files.earlier()?)));
        if let Some(find) = find.filter(|_| failed) {
            find.update(cx, |find, cx| if find.wants_earlier() { find.not_read(cx) });
        }
        let Some((client, (item, before))) = ask else { return };
        let (place, id) = (place.clone(), item.id.clone());
        let task = self.runtime.spawn(async move { client.read_chat_before(&id, before).await });
        cx.spawn(async move |weak, cx| {
            let came = matches!(task.await, Ok(Ok(())));
            let _ = weak.update(cx, |this, cx| {
                if let Some(talk) = this.agent_talk(&place).filter(|talk| talk.files.item() == Some(&item)) {
                    talk.older_failed = (!came).then(Instant::now);
                    if !came {
                        talk.files.earlier_failed();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// It drawn, as the chat's own transcript is; keys: where its blocks' keys (what's opened in them is kept by) are
    /// told from others' of the same words.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn agent_talk_list(
        &mut self, place: &Place, chat: &HostItem, find: Option<Entity<ChatFind>>, salt: usize, metrics: Metrics, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> List {
        let Some(talk) = self.agent_talk(place) else { return list(ListState::new(0, ListAlignment::Top, px(0.)), |_, _, _| column().into_any_element()) };
        let (shown, keys, rows, earlier) = (Rc::clone(&talk.shown), Rc::clone(&talk.keys), talk.list.clone(), talk.files.has_earlier());
        // (its new rows' heights are known once they've been laid out)
        if std::mem::take(&mut talk.unmeasured) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else if earlier && !shown.is_empty() && (wells::near_top(&rows) || find.as_ref().is_some_and(|find| find.read(cx).wants_earlier())) {
            self.agent_talk_older(place, find.as_ref(), cx);
        }
        if let Some(find) = &find {
            let said = shown.iter().map(|block| super::find::said(block, &self.disclosed));
            find.update(cx, |find, cx| find.read(Scroller::List(rows.clone()), said, earlier, window, cx));
        }
        let folder = self.network.read(|app| app.session(chat)?.cwd.clone().flatten());
        let base = self.link_base_of(chat, folder.clone().map(Into::into));
        let links = folder.map(|folder| (chat.host.clone(), folder));
        let (skin, disclosed, entity) = (Rc::clone(&self.skin), self.disclosed.clone(), cx.entity().downgrade());
        let (dark, asks) = (gpui_kit::ActiveTheme::theme(&**cx).mode.is_dark(), super::tool_cards::Asks::default());
        list(rows, move |index, window, cx| {
            md_links::set_base(base.clone());
            frontend_gpui::link_pills::set_place(links.clone());
            let (Some(block), Some(key)) = (shown.get(index), keys.get(index)) else { return column().into_any_element() };
            let item = transcript_item(&skin, block, salt.wrapping_add(index), salt.wrapping_add(*key), &disclosed, &asks, &entity, metrics, dark, window, cx);
            match &find {
                Some(find) => find.read(cx).mark(index, item, cx),
                None => item,
            }
        })
        .flex_1()
        .min_h_0()
        .w_full()
    }
}
