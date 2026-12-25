//! The one quiet line over a chat's message box: what's in its way from outside it (client_core::chat_line), its
//! button beside it; and a chat this machine's host lost while it was open, put right by itself where it can be.

use std::{cell::RefCell, collections::BTreeMap};

use client_core::{
    chat_line::{self, Act, Around, ChatLine, Kind},
    outbox::To,
    code_apart::{self, Older},
    state::HostItem,
    wire::types::{Info, Session},
};
use frontend_gpui::words::words;
use gpui::{AppContext as _, Context, Div, ParentElement, Styled, Window, div, prelude::FluentBuilder, px};
use gpui_kit::{ActiveTheme, button::Button};

use super::{Shell, app_update, view::row};

thread_local! {
    /// This app and this machine's host process on different code: every window's.
    static APART: RefCell<code_apart::Watch> = RefCell::default();
}

/// The button of a line over the message box or at the chat's end (Restart Daemon, Continue, Cancel): one size and one
/// look, as the lines stand one under another.
pub(super) fn line_button(id: impl Into<gpui::ElementId>, label: impl Into<gpui::SharedString>) -> Button {
    super::prefs_kit::text_button(id, label).outline().flex_shrink_0()
}

/// What the chat-line:KIND scenes say (the state itself, not only its words, is each render's where it can be made).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scene {
    Dropped,
    Retrying,
    Wedged,
    Apart,
    Elsewhere,
}

impl Scene {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "dropped" => Self::Dropped,
            "retrying" => Self::Retrying,
            "wedged" => Self::Wedged,
            "apart" => Self::Apart,
            "elsewhere" => Self::Elsewhere,
            _ => return None,
        })
    }

    fn line(self) -> ChatLine {
        use client_core::copy::say;
        let app = [("app", "Baude".into())];
        let (kind, text, waiting, button) = match self {
            Self::Dropped => (Kind::Dropped, say("chat_tile.host_away", &[("host", "daemon".into())]), true, None),
            Self::Retrying => {
                let what = say("chat_banner.api_status", &[("status", 529.into())]);
                let said = [("what", what.into()), ("attempt", 2.into()), ("max", 10.into())];
                (Kind::Retrying, say("chat_banner.retrying_attempt", &said), true, None)
            }
            Self::Wedged => (
                Kind::HostError,
                say("hosts.wedged", &[("host", "Daemon".into()), ("pid", "4242".into())]),
                false,
                Some((say("hosts.restart_wedged", &[]), Act::RestartWedged(0))),
            ),
            Self::Apart => (
                Kind::Apart,
                say("code_apart.daemon_older", &app),
                false,
                Some((say("code_apart.restart_daemon", &[]), Act::Restart(Older::Daemon))),
            ),
            Self::Elsewhere => (Kind::Elsewhere, say("chat_banner.active_elsewhere", &[]), false, None),
        };
        ChatLine { kind, text, waiting, button }
    }
}

impl Shell {
    pub(super) fn chat_line(&self) -> Option<ChatLine> {
        if let Some(scene) = self.scene_chat_line {
            return Some(scene.line());
        }
        let item = self.view.selected_chat.as_ref().filter(|c| !c.host.is_empty())?;
        let updating = app_update::found().ready().is_some();
        let retrying = self.history.retrying.as_deref().filter(|_| self.chat_busy());
        let showing = self.showing.as_ref().filter(|s| &s.chat == item);
        self.network.read(|app| {
            let mine = app.hosts.remotes.values().find(|r| r.mine() && r.alive()).and_then(|r| r.info.as_ref());
            chat_line::chat_line(app, item, Around {
                chat: self.current(),
                open_error: self.chat_open_error(),
                not_taken: showing.and_then(|s| s.not_taken.as_deref()),
                retrying,
                apart: APART.with_borrow(|w| w.now(mine, updating)),
            })
        })
    }

    /// The open chat as its host last had it: still its title once its host has it no more.
    pub(super) fn chat_was(&self) -> Option<&Session> {
        self.showing.as_ref().filter(|s| Some(&s.chat) == self.view.selected_chat.as_ref())?.was.as_ref()
    }

    /// Why the open chat's earlier messages aren't there, though it can be written to.
    pub(super) fn unread(&self) -> Option<String> {
        let item = self.view.selected_chat.as_ref()?;
        self.network.read(|app| chat_line::unread(app, item, self.chat_open_error()))
    }

    /// There's no one to send to (chat_line says why): the send button's off, what's written stays in the box.
    pub(super) fn no_send(&self) -> bool {
        self.chat_line().is_some_and(|line| line.no_send())
    }

    /// The line drawn, muted as the others over the box are.
    pub(super) fn chat_line_row(&self, line: ChatLine, caption: f32, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (ink, waiting) = (theme.muted_foreground, line.waiting);
        // (three dots stepping while it's waited out, their room kept: the words don't move)
        let lit = if waiting { self.tick_line(cx) } else { 0 };
        row()
            .px(px(10.))
            .pb(px(4.))
            .gap(px(8.))
            .items_center()
            .text_size(px(caption))
            .text_color(ink)
            .child(
                row().min_w_0().items_end()
                    .child(div().min_w_0().child(words("chat-line", line.text)))
                    .when(waiting, |el| {
                        el.children((0..3).map(|i| div().flex_shrink_0().when(i >= lit, |d| d.opacity(0.)).child(".")))
                    }),
            )
            .children(line.button.map(|(label, act)| {
                line_button("chat-line-act", label)
                    .on_click(cx.listener(move |this, _, window, cx| this.chat_line_act(act, window, cx)))
            }))
    }

    /// How many of its dots are lit now, the window drawn again a step on (one wait at a time).
    fn tick_line(&self, cx: &mut Context<Self>) -> usize {
        let step = client_core::dots::STEP;
        if !self.line_ticking.replace(true) {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(step).await;
                let _ = weak.update(cx, |this, cx| {
                    this.line_ticking.set(false);
                    this.line_step.set(this.line_step.get().wrapping_add(1));
                    cx.notify();
                });
            })
            .detach();
        }
        self.line_step.get() % 3 + 1
    }

    fn chat_line_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::NewChat => {
                let Some(item) = self.view.selected_chat.clone() else { return };
                // (known by another id since, maybe)
                let host = self.network.read(|app| app.hosts.known(&item.host).map(|r| r.key.clone()));
                let picked = self.new_host.replace(host.unwrap_or_else(|| item.host.clone()));
                self.new_carries = Some(item);
                self.start(self.cwd.clone(), cx);
                self.new_host = picked;
            }
            Act::RestartWedged(pid) => {
                let _inside = self.runtime.enter();
                self.network.restart_wedged(pid);
            }
            Act::Subscriptions => self.open_settings(Some("subscriptions"), window, cx),
            Act::Restart(older) => {
                APART.with_borrow_mut(code_apart::Watch::done);
                match older {
                    Older::App => self.restart_app(window, cx),
                    Older::Daemon => self.restart_older_daemon(cx),
                    Older::Both => self.restart_both(cx),
                    Older::Elsewhere => {}
                }
            }
        }
        cx.notify();
    }

    /// The host process put on the newer code: one from the site told to update, a checkout's restarted.
    fn restart_older_daemon(&mut self, cx: &mut Context<Self>) {
        let key = self.network.read(|app| {
            let mine = app.hosts.remotes.values().find(|r| r.mine())?;
            mine.info.as_ref()?.checkout.as_ref().is_none_or(Option::is_none).then(|| mine.key.clone())
        });
        match key {
            Some(key) => frontend_gpui::app_dialogs_ui::update_host(self, key, client_core::host_filter::this_machine(), cx),
            None => self.restart_daemon(cx),
        }
    }

    /// The host process restarted, then this app once it's said it will.
    fn restart_both(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.frame.local.clone() else { return };
        let client = self.network.client(&key);
        let task = self.runtime.spawn(async move {
            client_core::restart::send_restart(client, &client_core::restart::restart_msg(false)).await
        });
        let window = self.window;
        cx.spawn(async move |weak, cx| {
            let taken = matches!(task.await, Ok(Ok(Ok(_))));
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    // (refused, or an older one: asked, and what's wrong said, as Restart Daemon does)
                    if taken { this.restart_app(window, cx) } else { this.restart_daemon(cx) }
                });
            });
        })
        .detach();
    }

    /// This machine's host process looked at as it changes: whether it runs other code than this app (git's asked, off
    /// the main thread), drawn again when that's to be said.
    pub(super) fn follow_apart(&self, cx: &mut Context<Self>) {
        let info: Option<Info> = self.network.read(|app| {
            let info = app.hosts.remotes.values().find(|r| r.mine() && r.alive())?.info.as_ref()?;
            APART.with_borrow_mut(|w| w.wants(info)).then(|| info.clone())
        });
        let Some(info) = info else { return };
        let app: &mut gpui::App = cx;
        app.spawn(async move |cx| {
            let (older, info) = cx.background_executor().spawn(async move {
                (code_apart::older(client_core::app_update::running_build(), &info), info)
            }).await;
            let wait = APART.with_borrow_mut(|w| w.looked(client_core::app_update::running_build(), &info, older));
            if let Some(wait) = wait {
                cx.background_executor().timer(wait).await;
                let _ = cx.update(|cx| cx.refresh_windows());
            }
        })
        .detach();
    }

    /// The open chat as its host last had it (what it's put back with), and one the host has only as a transcript
    /// since: taken up again as it was.
    pub(super) fn follow_lost(&mut self, cx: &mut Context<Self>) {
        // (found gone while another chat was being started: tried now)
        if self.showing.as_ref().is_some_and(|s| !s.retaken && s.open_error.as_ref().is_some_and(chat_line::no_such_chat)) {
            self.chat_lost(cx);
        }
        let (Some(showing), Some(now)) = (self.showing.as_mut(), self.frame.current.as_ref()) else { return };
        if showing.chat.id != now.id {
            return;
        }
        if now.taken_up != Some(false) {
            showing.was = Some(as_it_was(now));
        } else if self.frame.local.as_ref() == Some(&showing.chat.host) {
            self.take_up_again(cx);
        }
    }

    /// The open chat's host has no such chat. On this machine: a draft nothing was sent in, a new chat in its place,
    /// its box as it is; a conversation, taken up again. Else, or if that fails, the line says so, and it isn't asked
    /// for again till it's listed or the host's connected to again.
    pub(super) fn chat_lost(&mut self, cx: &mut Context<Self>) {
        let Some(showing) = self.showing.as_ref() else { return };
        if self.frame.local.as_ref() != Some(&showing.chat.host) {
            return;
        }
        match &showing.was {
            Some(was) if was.draft == Some(true) => {
                if self.history.blocks.is_empty() && !showing.retaken {
                    self.replace_lost_draft(cx);
                }
            }
            Some(_) => self.take_up_again(cx),
            None => {}
        }
    }

    /// Once a loss: what it was is let go of as it's tried.
    fn take_up_again(&mut self, cx: &mut Context<Self>) {
        let Some(showing) = self.showing.as_mut().filter(|s| !s.retaken) else { return };
        // (only Claude's transcripts can be)
        let Some(was) = showing.was.clone().filter(|w| {
            client_core::models::program(w.model.clone().flatten().as_deref().unwrap_or_default()) == "claude"
        }) else { return };
        let Some(client) = self.network.client(&showing.chat.host) else { return };
        showing.retaken = true;
        let (item, well) = (showing.chat.clone(), if self.drawing_inactive { self.drawing_well } else { self.active_well() });
        let task = self.runtime.spawn(async move { client.take_up(&was).await });
        cx.spawn(async move |weak, cx| {
            let taken = task.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                this.with_well(well, |pane| {
                    let Some(showing) = pane.showing.as_mut().filter(|s| s.chat == item) else { return };
                    match taken {
                        // (attached again as the window's next read: what it was attached to was only its transcript)
                        Ok(_) => {
                            showing.open_error = None;
                            if pane.attached.as_ref() == Some(&item) {
                                pane.attached = None;
                                super::held_attach(&item, -1);
                            }
                        }
                        // (nothing kept of it here: no longer had, and no more to say)
                        Err(why) if why.starts_with("no conversation") => {}
                        Err(why) => showing.not_taken = Some(why),
                    }
                });
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// A host that came back with another id (its data made again, at the same place): a chat shown or written in is
    /// that chat still, on the host as it's known now, once that lists it (another machine at that address has no such
    /// chat). What's shown, written and on its way stays; it's attached again as any is whose host is back. The host
    /// picked beside New session is it still too.
    pub(super) fn follow_host_ids(&mut self, cx: &mut Context<Self>) {
        let (chats, picked) = self.network.read(|app| {
            let now = |key: &str| app.hosts.known(key).filter(|r| r.key != key);
            let shown = self.wells.iter().filter_map(|w| self.well_chat(w.id)).chain(self.view.selected_chat.clone());
            let written = self.drafts.iter().map(|(chat, _)| chat.clone()).chain(self.attachments.keys().flatten().cloned());
            let sent = self.outbox.iter().filter_map(|m| match &m.to { To::Chat(chat) => Some(chat.clone()), _ => None });
            let agents = self.quad.iter().flat_map(|q| q.agents.values().map(|p| p.chat.clone()));
            let chats: BTreeMap<HostItem, HostItem> = shown.chain(written).chain(sent).chain(agents)
                .filter_map(|chat| {
                    let host = now(&chat.host).filter(|r| r.chats_listed && r.chats.iter().any(|c| c.id == chat.id))?;
                    Some((chat.clone(), HostItem { host: host.key.clone(), id: chat.id }))
                })
                .collect();
            let picked = self.picked_new_host().and_then(|key| Some((now(&key).filter(|r| r.alive())?.key.clone(), key)));
            (chats, picked)
        });
        for (old, new) in &chats {
            self.chat_renamed(old, new);
        }
        if let Some((now, was)) = picked {
            if let Some(pick) = self.draft_to.as_mut().filter(|p| p.host == was) {
                pick.host = now.clone();
            }
            if self.new_host.as_ref() == Some(&was) {
                self.new_host = Some(now.clone());
            }
            if self.kept_host().is_some_and(|(key, _)| key == was) {
                self.save_setting(move |s| s.new_session_host = Some(now));
            }
        }
        if !chats.is_empty() {
            cx.notify();
        }
    }

    /// old is new from now on, wherever the window has it: the same chat, its host known by another id.
    fn chat_renamed(&mut self, old: &HostItem, new: &HostItem) {
        let put = |item: &mut Option<HostItem>| {
            if item.as_ref() == Some(old) {
                *item = Some(new.clone());
            }
        };
        let wells: Vec<_> = self.wells.iter().map(|w| w.id).chain([self.active_well()]).collect();
        for well in wells {
            self.with_well(well, |this| {
                if this.view.selected_chat.as_ref() != Some(old) {
                    return;
                }
                put(&mut this.view.selected_chat);
                put(&mut this.history_key);
                put(&mut this.continuing);
                put(&mut this.cancelling);
                this.reading_pages = None;
                this.fetching_older.clear();
                this.draft_renamed(old, new);
                if this.attached.take_if(|chat| chat == old).is_some() {
                    super::held_attach(old, -1);
                }
                this.showing = this.showing.take().map(|s| if s.chat == *old { s.renamed(new.clone()) } else { s });
            });
        }
        self.drafts.renamed(old, new);
        if let Some(files) = self.attachments.remove(&Some(old.clone())) {
            self.attachments.entry(Some(new.clone())).or_default().extend(files);
        }
        self.child_drafts.renamed(old, new);
        if self.carried_children.remove(old) {
            self.carried_children.insert(new.clone());
        }
        put(&mut self.pending_chat);
        put(&mut self.pending_parent);
        for pane in self.quad.iter_mut().flat_map(|q| q.agents.values_mut()).filter(|p| p.chat == *old) {
            pane.chat = new.clone();
        }
        if let Some(pick) = &mut self.draft_to {
            put(&mut pick.chat);
        }
        if let Some((chat, _)) = &mut self.replying && chat == old {
            *chat = new.clone();
        }
        self.outgoing_renamed(old, new);
        self.voice.renamed(old, new);
    }

    /// What's written for the open chat, its files with it, made new's: saved on its host as it opens.
    pub(super) fn carry_box(&mut self, old: &HostItem, new: &HostItem, cx: &mut Context<Self>) {
        let text = self.draft_put.clone().map(Into::into).unwrap_or_else(|| self.composer.read(cx).value());
        self.carried_children.insert(new.clone());
        client_core::chat::transfer_draft(&mut self.drafts, &mut self.attachments, old, new, text);
    }

    fn replace_lost_draft(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let Some(showing) = self.showing.as_mut() else { return };
        let Some(was) = showing.was.clone() else { return };
        showing.retaken = true;
        let old = showing.chat.clone();
        let options = client_core::chat::ChatOptions {
            model: was.model.clone().flatten(),
            effort: was.effort.clone().flatten(),
            mode: was.mode.clone().flatten(),
            fast: was.fast == Some(true),
            group: was.group.clone().flatten(),
            account: was.account.clone().flatten().map(|a| a.id),
        };
        // (a chat's New session: still that chat's)
        let child = self.child_drafts.parent(&old).and_then(|parent| {
            let mut child = self.child_drafts.resume(&parent)?.clone();
            child.options = options.clone();
            child.child.account = options.account.clone();
            Some((parent, child))
        });
        // (one to move to the host picked beside it still is)
        let pick = self.draft_to.take().map(|mut pick| {
            pick.chat.take_if(|chat| *chat == old);
            pick
        });
        self.replace_draft(child, was.cwd.clone().flatten(), options, old.host, cx);
        self.draft_to = pick;
    }
}

/// What a chat's put back with.
fn as_it_was(now: &Session) -> Session {
    Session {
        id: now.id.clone(),
        cwd: now.cwd.clone(),
        model: now.model.clone(),
        effort: now.effort.clone(),
        mode: now.mode.clone(),
        fast: now.fast,
        title: now.title.clone(),
        group: now.group.clone(),
        draft: now.draft,
        account: now.account.clone(),
        ..Default::default()
    }
}
