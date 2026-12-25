//! What the panel's lists keep of each chat (client_core::side_panel::kept), read from what its host relays as it
//! comes, and what they ask its host for: its subagents' files, its processes' output.

use std::{
    collections::HashMap,
    sync::Arc,
    time::Duration,
};

use client_core::{
    connection::Error,
    history::ChatBlock,
    rt,
    side_panel::{
        kept::{AgentHead, ChatLists},
        rows::{Folded, fold},
        work::{self, AgentPage, Subagents},
    },
    state::HostItem,
    wire::types::Session,
};
use leptos::{prelude::*, task::spawn_local};

use crate::app::Shell;

/// One chat's lists, and its subagents' files.
#[derive(Default)]
pub struct Chat {
    lists: ChatLists,
    files: Subagents,
    /// Gone once the subagent's transcript that's being read isn't shown any more.
    shows: Arc<()>,
    /// Its files are being asked for; how many times running that failed.
    fetching: bool,
    failed: u32,
}

#[derive(Clone, Copy)]
pub struct Lists {
    chat: Memo<Option<HostItem>>,
    chats: StoredValue<HashMap<HostItem, Chat>>,
    /// Counts up as what's kept changes.
    stamp: RwSignal<u64>,
    /// The transcript of the subagent whose page is open.
    talk: RwSignal<Vec<Arc<ChatBlock>>>,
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
            talk: RwSignal::new(Vec::new()),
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
                self.chats.with_value(|all| f(item.as_ref().and_then(|c| all.get(c)).map(|c| &c.lists), listing))
            })
        })
    }

    /// What's been done on the open chat's pages: f, then what they show made again.
    pub fn change(self, f: impl FnOnce(&mut ChatLists, Option<&Session>)) {
        let Some(item) = self.chat.get_untracked() else { return };
        self.shell.get_value().network.read(|app| {
            let listing = app.session(&item);
            self.chats.update_value(|all| f(&mut all.entry(item.clone()).or_default().lists, listing));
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
                // (not one whose subagents are being asked for: what comes is only what's new since those held)
                for (other, chat) in all.iter_mut().filter(|(other, chat)| **other != item && !chat.fetching) {
                    if transcript(other).is_none_or(|t| t.held().is_none()) {
                        chat.lists.let_go();
                        chat.files = Subagents::default();
                    }
                }
                let Chat { lists: chat, files, shows, .. } = all.entry(item.clone()).or_default();
                if let Some(transcript) = transcript(&item) {
                    chat.read(transcript, files);
                }
                let task = chat.agent_shown.as_deref().and_then(|id| chat.work.agent(id));
                let was = files.shown().map(str::to_owned);
                files.show(chat.agent_shown.as_deref().map(|call| AgentPage {
                    call,
                    task: task.map(|t| t.task_id.as_str()),
                    counted: task.is_none_or(|t| !t.told_usage),
                }));
                if was != chat.agent_shown {
                    *shows = Arc::default();
                }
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
        self.talked(&item);
        self.stamp.update(|n| *n += 1);
        let Some(client) = network.client(&item.host) else { return };
        let ask = network.read(|app| {
            let listing = app.session(&item);
            let stamp = listing.and_then(|l| l.subagents.as_ref()).map(ToString::to_string);
            self.chats.try_update_value(|all| {
                let chat = all.get_mut(&item).filter(|chat| !chat.fetching)?;
                let ask = chat.files.ask(&item, stamp.as_deref())?;
                chat.fetching = true;
                Some((ask, Arc::downgrade(&chat.shows)))
            }).flatten()
        });
        let Some((ask, shows)) = ask else { return };
        spawn_local(async move {
            let got = work::fetch_subagents(&network, &client, &item, ask, &shows).await;
            let wait = self.chats.try_update_value(|all| {
                let chat = all.get_mut(&item)?;
                chat.fetching = false;
                match got {
                    Ok(got) => {
                        chat.failed = 0;
                        chat.files.take(&network, got);
                        chat.lists.work.take_subagents(&chat.files);
                        None
                    }
                    // (it won't: asked again only once there's more)
                    Err(Error::Refused { .. }) => None,
                    // (its host lost on the way: asked again in a while)
                    Err(_) => {
                        chat.files.unasked();
                        chat.failed += 1;
                        Some(Duration::from_secs(2 << chat.failed.min(5)))
                    }
                }
            });
            let Some(wait) = wait else { return };
            if let Some(wait) = wait {
                rt::sleep(wait).await;
            }
            // (signed out meanwhile: nothing to draw)
            if self.chats.try_with_value(|_| ()).is_some() {
                self.refresh();
            }
        });
    }

    /// What's come of the transcript of the subagent shown, taken in and drawn.
    fn talked(self, item: &HostItem) {
        let network = self.shell.get_value().network;
        let blocks = self.chats.try_update_value(|all| {
            let files = &mut all.get_mut(item)?.files;
            // (what's long to read is read here too: a page has no other thread)
            while let Some(reading) = files.read(&network) {
                files.come(reading.run());
            }
            let changed = files.changed().is_some() || files.blocks().is_empty();
            changed.then(|| files.blocks().to_vec())
        });
        if let Some(blocks) = blocks.flatten()
            && !(blocks.is_empty() && self.talk.with_untracked(Vec::is_empty))
        {
            self.talk.set(blocks);
        }
    }

    pub fn talk(self) -> Signal<Vec<Arc<ChatBlock>>> {
        self.talk.into()
    }

    /// The page before what's held of that transcript asked for, it being scrolled up to: once per place, and one that
    /// fails again as it's next scrolled there.
    pub fn earlier(self) {
        let Some(item) = self.chat.get_untracked() else { return };
        let Some(client) = self.shell.get_value().network.client(&item.host) else { return };
        let ask = self.chats.try_update_value(|all| all.get_mut(&item)?.files.earlier()).flatten();
        let Some((of, before)) = ask else { return };
        spawn_local(async move {
            if client.read_chat_before(&of.id, before).await.is_err() {
                self.chats.try_update_value(|all| {
                    if let Some(chat) = all.get_mut(&item).filter(|chat| chat.files.item() == Some(&of)) {
                        chat.files.earlier_failed();
                    }
                });
            }
        });
    }

    /// The header of the subagent's page that's open.
    pub fn agent_head(self) -> Memo<Option<AgentHead>> {
        Memo::new(move |_| {
            self.stamp.track();
            let item = self.chat.get()?;
            self.shell.get_value().read(|app| {
                let listing = app.session(&item);
                self.chats.with_value(|all| all.get(&item).and_then(|chat| chat.lists.agent_head(listing, &chat.files)))
            })
        })
    }

    /// The Subagents page's rows, those long finished apart.
    pub fn subagents(self) -> Memo<Folded> {
        Memo::new(move |_| {
            self.read(|chat, listing| {
                chat.map(|c| fold(c.work.agent_rows(listing), &c.agents_clock, rt::Instant::now())).unwrap_or_default()
            })
        })
    }

    /// The open chat's processes' output read: those running and those never read.
    pub async fn read_outputs(self) {
        let Some(Some(item)) = self.chat.try_get_untracked() else { return };
        let network = self.shell.get_value().network;
        let Some(client) = network.client(&item.host) else { return };
        let asks = network.read(|app| {
            let listing = app.session(&item);
            self.chats.try_update_value(|all| Some(all.get_mut(&item)?.lists.ask_outputs(listing, false))).flatten()
        });
        let mut tails = Vec::new();
        for (task, path) in asks.unwrap_or_default() {
            let text = work::output_tail(Some(&client), &item.id, &path).await;
            tails.push((task, text));
        }
        if self.chats.try_update_value(|all| all.get_mut(&item).is_some_and(|chat| chat.lists.took_outputs(tails))) == Some(true) {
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
