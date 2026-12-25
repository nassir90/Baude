//! What the panel's lists keep of each chat (client_core::side_panel::kept), read from what its host relays as it
//! comes, and what they ask its host for: its subagents' files, its processes' output.

use std::{collections::HashMap, time::Duration};

use client_core::{
    rt,
    side_panel::{kept::ChatLists, rows::Folded, rows::fold, work},
    state::HostItem,
    wire::types::Session,
};
use leptos::{prelude::*, task::spawn_local};

use crate::app::Shell;

#[derive(Clone, Copy)]
pub struct Lists {
    chat: Memo<Option<HostItem>>,
    chats: StoredValue<HashMap<HostItem, ChatLists>>,
    /// Counts up as what's kept changes.
    stamp: RwSignal<u64>,
    shell: StoredValue<Shell>,
    /// The next row's fold into Finished, waited for.
    refold: StoredValue<Option<rt::Task>>,
}

impl Lists {
    pub fn new(shell: &Shell, chat: Memo<Option<HostItem>>, open: Memo<bool>) -> Self {
        let this = Self {
            chat,
            chats: StoredValue::default(),
            stamp: RwSignal::new(0),
            shell: StoredValue::new(shell.clone()),
            refold: StoredValue::new(None),
        };
        let shell = shell.clone();
        Effect::new(move |_| {
            shell.revision.track();
            let chat = this.chat.get();
            // (one never looked at isn't read till it is)
            if open.get() || chat.is_some_and(|c| this.chats.with_value(|all| all.contains_key(&c))) {
                this.refresh();
            }
        });
        this
    }

    /// f given the open chat's lists, if they've been read, and its listing. Read again as either changes.
    pub fn read<R>(self, f: impl FnOnce(Option<&ChatLists>, Option<&Session>) -> R) -> R {
        self.stamp.track();
        self.chat.with(|item| {
            let shell = self.shell.get_value();
            shell.read(|app| {
                let listing = item.as_ref().and_then(|c| app.session(c));
                self.chats.with_value(|all| f(item.as_ref().and_then(|c| all.get(c)), listing))
            })
        })
    }

    /// What's been done on the open chat's pages: f, then what they show made again.
    pub fn change(self, f: impl FnOnce(&mut ChatLists, Option<&Session>)) {
        let Some(item) = self.chat.get_untracked() else { return };
        self.shell.get_value().network.read(|app| {
            let listing = app.session(&item);
            self.chats.update_value(|all| f(all.entry(item.clone()).or_default(), listing));
        });
        self.refresh();
    }

    /// The open chat's lists brought up to what's come of it, and what's new of its subagents' files asked for.
    fn refresh(self) {
        let Some(item) = self.chat.get_untracked() else { return };
        let network = self.shell.get_value().network;
        let now = rt::Instant::now();
        let due = network.read(|app| {
            let listing = app.session(&item);
            let transcript = |of: &HostItem| app.hosts.remotes.get(&of.host).and_then(|r| r.transcripts.get(&of.id));
            self.chats.try_update_value(|all| {
                for (other, chat) in all.iter_mut().filter(|(other, _)| **other != item) {
                    chat.open(false);
                    if transcript(other).is_none_or(|t| t.held().is_none()) {
                        chat.let_go();
                    }
                }
                let chat = all.entry(item.clone()).or_default();
                if let Some(transcript) = transcript(&item) {
                    chat.read(transcript);
                }
                chat.open(true);
                let (agents, procs) = (chat.work.agent_rows(listing), chat.work.process_rows(listing));
                chat.agents_clock.see(&agents, now);
                chat.procs_clock.see(&procs, now);
                [fold(agents, &chat.agents_clock, now).due, fold(procs, &chat.procs_clock, now).due].into_iter().flatten().min()
            })
        });
        self.refold.set_value(due.flatten().map(|due| {
            rt::spawn(async move {
                rt::sleep(due + Duration::from_secs(1)).await;
                // (not from inside its own wait: refresh lets go of that)
                spawn_local(async move { self.refresh() });
            })
        }));
        self.stamp.update(|n| *n += 1);
        let Some(client) = network.client(&item.host) else { return };
        let ask = network.read(|app| {
            let listing = app.session(&item);
            self.chats.try_update_value(|all| all.get_mut(&item)?.ask_subagents(listing)).flatten()
        });
        let Some(ask) = ask else { return };
        spawn_local(async move {
            let got = work::fetch_subagents(&client, &item.id, ask).await.ok();
            let kept = self.chats.try_update_value(|all| all.get_mut(&item).map(|chat| chat.took_subagents(got)));
            // (signed out meanwhile: nothing to draw)
            if kept.is_some() {
                self.refresh();
            }
        });
    }

    /// The open chat's processes' output read: those running and those never read.
    pub async fn read_outputs(self) {
        let Some(Some(item)) = self.chat.try_get_untracked() else { return };
        let network = self.shell.get_value().network;
        let Some(client) = network.client(&item.host) else { return };
        let asks = network.read(|app| {
            let listing = app.session(&item);
            self.chats.try_update_value(|all| Some(all.get_mut(&item)?.ask_outputs(listing, false))).flatten()
        });
        let mut tails = Vec::new();
        for (task, path) in asks.unwrap_or_default() {
            let text = work::output_tail(Some(&client), &item.id, &path).await;
            tails.push((task, text));
        }
        if self.chats.try_update_value(|all| all.get_mut(&item).is_some_and(|chat| chat.took_outputs(tails))) == Some(true) {
            self.stamp.update(|n| *n += 1);
        }
    }

    /// Something asked of the open chat's host (a process stopped).
    pub fn stop(self, task: String) {
        let Some(item) = self.chat.get_untracked() else { return };
        let Some(client) = self.shell.get_value().network.client(&item.host) else { return };
        spawn_local(async move {
            let _ = work::stop_task(&client, &item.id, &task).await;
        });
    }

    /// The Processes page's rows, those long finished apart.
    pub fn processes(self) -> Memo<Folded> {
        Memo::new(move |_| {
            self.read(|chat, listing| {
                chat.map(|c| fold(c.work.process_rows(listing), &c.procs_clock, rt::Instant::now())).unwrap_or_default()
            })
        })
    }
}
