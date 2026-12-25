//! What the left bar's parts share, and what they do: a new session begun (on the host picked, in a folder, under
//! another chat), chats renamed, archived, trashed, moved to groups and under Bots (the desktop's shell/row_menu.rs
//! and start). A host's refusal is said in the status line.

use std::{collections::{BTreeMap, BTreeSet}, future::Future};

use client_core::{
    chat::{ChatOptions, ChildDraft, ChildDrafts, ChildOf, start_request},
    connection::{Client, Error},
    copy::say,
    desktop::{self, DraftMove, SidebarGroup},
    host_filter::{Listed, host_list},
    row_menu::{self, GroupsBefore, Picks, RowFacts, TrashDetails},
    state::{HiddenChat, HostItem},
    wire::types::{BotFields, ErrorCode},
};
use leptos::{prelude::*, task::spawn_local};

use crate::{
    app::Shell,
    overlay::{Ask, Over},
    settings::Saved,
};

/// A dialog of the bar's own.
#[derive(Clone, PartialEq)]
pub enum Opened {
    /// Open a folder on this host (its key, its name).
    Folder(String, String),
    /// Promote, or Bot Settings.
    Bot(HostItem),
    Access(HostItem, String),
}

/// A chat begun under another and not sent yet: its row's shown under its parent as it's written.
#[derive(Clone, PartialEq)]
struct Child {
    parent: HostItem,
    /// None while its host's still starting it.
    chat: Option<HostItem>,
}

#[derive(Clone)]
pub struct Bar {
    pub shell: Shell,
    pub over: Over,
    pub saved: Saved,
    pub picks: RwSignal<Picks>,
    pub opened: RwSignal<Option<Opened>>,
    /// The rows being dragged (empty: none).
    pub dragged: RwSignal<Vec<HostItem>>,
    pub groups: Memo<Vec<SidebarGroup>>,
    starting: RwSignal<bool>,
    child: RwSignal<Option<Child>>,
    /// The New session open, to go to another host picked for it once it can.
    moving: RwSignal<Option<(HostItem, String)>>,
    drafts: StoredValue<ChildDrafts>,
    /// The folder last opened on each host.
    folders: StoredValue<BTreeMap<String, String>>,
}

pub fn bar() -> Bar {
    expect_context::<Bar>()
}

/// Where a new session goes.
#[derive(Clone, Default)]
struct Start {
    host: String,
    cwd: Option<String>,
    under: Option<HostItem>,
    /// The chat it takes the place of, whose unsent words go with it.
    from: Option<HostItem>,
}

impl Bar {
    pub fn new(shell: &Shell, over: Over, saved: Saved) -> Self {
        let child = RwSignal::new(None::<Child>);
        // (worked out once per change, and drawn again only where it differs)
        let groups = {
            let shell = shell.clone();
            Memo::new(move |_| {
                let view = shell.view.get();
                let meta = saved.with(|s| s.meta_chats.clone().unwrap_or_default());
                let child = child.get();
                shell.read(|app| {
                    let mut groups = desktop::sidebar_groups(app, &view, None, &[]);
                    desktop::hide_meta_chats(&mut groups, None, &meta);
                    if let Some(child) = child {
                        let typed = child
                            .chat
                            .as_ref()
                            .and_then(|c| app.hosts.remotes.get(&c.host)?.chat_drafts.get(&c.id)?.as_ref())
                            .map(|d| d.text.clone())
                            .unwrap_or_default();
                        if let Some(chat) = &child.chat {
                            for group in &mut groups {
                                group.rows.retain(|row| !row.unsaved || row.host != chat.host || row.chat.id != chat.id);
                            }
                        }
                        desktop::place_pending(&mut groups, &child.parent, &typed);
                    }
                    groups
                })
            })
        };
        let bar = Self {
            shell: shell.clone(),
            over,
            saved,
            picks: RwSignal::new(Picks::default()),
            opened: RwSignal::new(None),
            dragged: RwSignal::new(Vec::new()),
            groups,
            starting: RwSignal::new(false),
            child,
            moving: RwSignal::new(None),
            drafts: StoredValue::new(ChildDrafts::default()),
            folders: StoredValue::new(BTreeMap::new()),
        };
        bar.follow();
        bar
    }

    /// What the bar keeps up as things change: the list as the settings have it, hosts deactivated, a child begun
    /// till it's sent, a New session on its way to another host.
    fn follow(&self) {
        let (saved, view) = (self.saved, self.shell.view);
        Effect::new(move |_| {
            if !saved.known() {
                return;
            }
            let mut now = view.get_untracked();
            if saved.with(|s| now.take_settings(s)) {
                view.set(now);
            }
        });
        let bar = self.clone();
        Effect::new(move |_| {
            if !saved.known() {
                return;
            }
            let off: BTreeSet<String> = saved.with(|s| s.deactivated_hosts.clone().unwrap_or_default());
            let another: Vec<(String, bool)> = bar.shell.read(|app| {
                app.hosts.remotes.values().filter(|r| r.deactivated != off.contains(&r.key)).map(|r| (r.key.clone(), !r.deactivated)).collect()
            });
            for (key, off) in another {
                bar.shell.network.deactivate(&key, off);
            }
        });
        let bar = self.clone();
        Effect::new(move |_| {
            let Some(Child { chat: Some(chat), .. }) = bar.child.get() else { return };
            if view.with(|v| v.selected_chat.as_ref() != Some(&chat)) || bar.listed_draft(&chat) == Some(false) {
                bar.child.set(None);
            }
        });
        let bar = self.clone();
        Effect::new(move |_| {
            let Some((chat, host)) = bar.moving.get() else { return };
            let next = if view.with(|v| v.selected_chat.as_ref() != Some(&chat)) {
                DraftMove::Stay
            } else {
                bar.shell.read(|app| desktop::draft_move(app, &chat, &host))
            };
            if next == DraftMove::Wait || bar.starting.get() {
                return;
            }
            bar.moving.set(None);
            if next == DraftMove::Move {
                let cwd = bar.folders.with_value(|f| f.get(&host).cloned());
                bar.begin(Start { host, cwd, from: Some(chat), under: None });
            }
        });
    }

    /// Whether its host lists chat, and as one not sent yet.
    fn listed_draft(&self, chat: &HostItem) -> Option<bool> {
        self.shell.read(|app| Some(app.hosts.remotes.get(&chat.host)?.chats.iter().find(|c| c.id == chat.id)?.draft == Some(true)))
    }

    /// The host new sessions start on, and its name: the one picked (there or not), else the first there is.
    pub fn new_host(&self) -> Option<(String, String)> {
        let picked = self.saved.with(|s| s.new_session_host.clone().filter(|k| !k.is_empty()).map(|k| (k, s.new_session_host_name.clone())));
        self.shell.read(|app| match picked {
            Some((key, name)) => {
                let now = app.hosts.known(&key).and_then(|r| r.label()).map(str::to_owned);
                Some((key.clone(), now.or(name).unwrap_or(key)))
            }
            None => host_list(app, Listed::Reached).into_iter().next().map(|h| (h.remote, h.name)),
        })
    }

    /// A host picked beside New session: new sessions start on it from now on, and one open with nothing sent in it
    /// yet goes there.
    pub fn pick_host(&self, key: String, name: String) {
        let to = key.clone();
        self.saved.change(move |s| {
            s.new_session_host = Some(key);
            s.new_session_host_name = Some(name);
        });
        self.moving.set(self.shell.view.with_untracked(|v| v.selected_chat.clone()).map(|chat| (chat, to)));
    }

    /// New session: a blank chat on the host picked, in the folder last opened there (else its home).
    pub fn new_session(&self) {
        let Some((host, name)) = untrack(|| self.new_host()) else {
            return self.over.say(say("hosts.none_reached", &[]));
        };
        if let Some(why) = self.in_the_way(&host, &name) {
            return self.over.say(why);
        }
        let cwd = self.folders.with_value(|f| f.get(&host).cloned());
        self.begin(Start { host, cwd, ..Default::default() });
    }

    /// What's in the way of a host, as it's said over its chats; None while it's there.
    pub fn in_the_way(&self, key: &str, name: &str) -> Option<String> {
        self.shell.read(|app| desktop::host_state(app, key, name))
    }

    /// A folder's +: a blank chat in it, on its host.
    pub fn session_in(&self, host: String, folder: String) {
        self.begin(Start { host, cwd: Some(folder), ..Default::default() });
    }

    /// Open folder's Open: a blank chat there, the folder the one new sessions there start in from now on.
    pub fn open_folder(&self, host: String, folder: String) {
        self.folders.update_value(|f| drop(f.insert(host.clone(), folder.clone())));
        self.session_in(host, folder);
    }

    pub fn folder_on(&self, host: &str) -> Option<String> {
        self.folders.with_value(|f| f.get(host).cloned())
    }

    /// A row's New session: the one begun under it before and not sent yet, else a new one, its child.
    fn session_under(&self, parent: &HostItem, cwd: Option<String>) {
        if let Some(chat) = self.drafts.with_value(|d| d.resume(parent).map(|d| d.chat.clone())) {
            match untrack(|| self.listed_draft(&chat)) {
                Some(true) => {
                    self.child.set(Some(Child { parent: parent.clone(), chat: Some(chat.clone()) }));
                    return self.shell.view.update(|v| v.open_chat(chat));
                }
                _ => self.drafts.update_value(|d| d.sent(&chat)),
            }
        }
        self.begin(Start { host: parent.host.clone(), cwd, under: Some(parent.clone()), from: None });
    }

    /// Starts a chat with nothing in it on its host, and opens it once it's there; why it couldn't, said.
    fn begin(&self, start: Start) {
        if self.starting.get_untracked() {
            return;
        }
        let Start { host, cwd, under, from } = start;
        let (view, network) = (self.shell.view, self.shell.network.clone());
        let mut child = under.as_ref().and_then(|p| network.read(|app| ChildOf::of(app, p)));
        let mut options = ChatOptions::new_chat();
        match child.as_mut() {
            Some(child) => child.inherit_options(&mut options),
            None => {
                let group = view.with_untracked(|v| self.groups.with_untracked(|g| network.read(|app| desktop::new_chat_group(app, v, g))));
                // (listed where it's put: its group picked in the filter too)
                if view.with_untracked(|v| !v.sidebar_groups.is_empty() && !v.sidebar_groups.contains(&group)) {
                    self.saved.change(|s| drop(s.sidebar_groups.get_or_insert_with(Default::default).insert(group.clone())));
                }
                options.group = Some(group);
            }
        }
        options.mode = Some(options.mode_or_default());
        let request = start_request(cwd.as_deref(), &options, "", None, child.as_ref());
        let named = network.read(|app| app.hosts.name_of(&host).map(str::to_owned)).unwrap_or_else(|| host.clone());
        self.over.hush();
        self.starting.set(true);
        self.child.set(under.clone().map(|parent| Child { parent, chat: None }));
        let bar = self.clone();
        let was_open = view.with_untracked(|v| v.selected_chat.clone());
        spawn_local(async move {
            let started = network.start_session(&host, &named, request).await;
            if bar.starting.try_set(false).is_some() {
                return;
            }
            let session = match started {
                Ok(session) => session,
                Err(why) => {
                    bar.child.set(None);
                    return bar.over.say(say("new_session.host_refused", &[("host", named.as_str().into()), ("why", why.to_string().into())]));
                }
            };
            let chat = HostItem { host, id: session.id };
            if let Some(from) = &from {
                bar.carry(from, &chat).await;
            }
            // (another chat opened while it started: that one's left open, the new one in the list once it's written in)
            if bar.shell.view.with_untracked(|v| v.selected_chat != was_open) {
                return bar.child.set(None);
            }
            if let (Some(parent), Some(child)) = (under, child) {
                bar.drafts.update_value(|d| d.remember(parent.clone(), ChildDraft { chat: chat.clone(), child, cwd, options }));
                bar.child.set(Some(Child { parent, chat: Some(chat.clone()) }));
            }
            bar.shell.view.update(|v| v.open_chat(chat));
        });
    }

    /// What's written and not sent in one chat, put in the box of the one in its place.
    async fn carry(&self, from: &HostItem, to: &HostItem) {
        let written = self.shell.network.read(|app| {
            app.hosts.remotes.get(&from.host)?.chat_drafts.get(&from.id)?.as_ref().map(|d| d.text.clone())
        });
        if let (Some(text), Some(client)) = (written.filter(|t| !t.trim().is_empty()), self.shell.network.client(&to.host)) {
            let save = client_core::boxdraft::put_msg(&to.id, &text);
            let _ = client.call_or_error::<_, client_core::wire::types::DraftSaved>(&save).await;
        }
    }

    /// An op on a chat by its host, then what follows it; a refusal said in the status line.
    fn does<F, Fut, T>(&self, item: &HostItem, op: &'static str, run: F, then: impl FnOnce(&Bar, T) + 'static)
    where
        F: FnOnce(Client, String) -> Fut,
        Fut: Future<Output = Result<T, Error>> + 'static,
        T: 'static,
    {
        let host = self.host_name(&item.host);
        let Some(client) = self.shell.network.client(&item.host) else {
            return self.over.say(untrack(|| self.in_the_way(&item.host, &host)).unwrap_or_else(|| say("hosts.down", &[("host", host.into())])));
        };
        let (done, bar) = (run(client, item.id.clone()), self.clone());
        spawn_local(async move {
            match done.await {
                Ok(answer) => then(&bar, answer),
                Err(why) => bar.refused(op, &host, &why),
            }
        });
    }

    fn refused(&self, op: &str, host: &str, why: &Error) {
        self.over.say(say("trash.host_refused", &[("op", op.into()), ("host", host.into()), ("why", why.to_string().into())]));
    }

    pub fn host_name(&self, key: &str) -> String {
        self.shell.network.read(|app| app.hosts.name_of(key).map(str::to_owned)).unwrap_or_else(|| key.to_owned())
    }

    pub fn new_session_for(&self, facts: &RowFacts) {
        self.session_under(&facts.item, facts.cwd.clone());
    }

    /// Rename…: a chat's title, or a Bot's name.
    pub fn rename(&self, facts: &RowFacts) {
        let (item, bot) = (facts.item.clone(), facts.bot.is_some());
        let now = facts.bot.clone().unwrap_or_else(|| facts.title.clone());
        let (bar, before) = (self.clone(), now.clone());
        self.over.ask(Ask::Name {
            heading: say(if bot { "sidebar.rename_bot" } else { "sidebar.rename_session" }, &[]),
            label: say("common.name", &[]),
            value: now,
            go: say("common.rename", &[]),
            act: std::sync::Arc::new(move |typed| {
                let Some(name) = row_menu::changed_name(&before, &typed) else { return };
                if bot {
                    let fields = BotFields { name, ..Default::default() };
                    bar.does(&item, "bot", |c, id| async move { c.set_bot(&id, Some(fields)).await }, |_, _| {});
                } else {
                    bar.does(&item, "rename", |c, id| async move { c.rename_chat(&id, &name).await }, |_, _| {});
                }
            }),
        });
    }

    pub fn unbot(&self, item: &HostItem) {
        self.does(item, "bot", |c, id| async move { c.set_bot(&id, None).await }, |_, _| {});
    }

    pub fn stop(&self, item: &HostItem) {
        self.does(item, "stop", |c, id| async move { c.stop_chat(&id).await }, |_, _| {});
    }

    pub fn persist(&self, item: &HostItem) {
        self.does(item, "persist", |c, id| async move { c.persist_chat(&id).await }, |_, _| {});
    }

    pub fn archive(&self, item: &HostItem, archived: bool) {
        self.does(item, if archived { "archive" } else { "unarchive" }, move |c, id| async move { c.archive_chat(&id, archived).await }, |_, _| {});
    }

    /// Rotate, or Demote; refused as its Bot's still running something in the background, asked again with Rotate
    /// Anyway, saying what.
    pub fn rotate(&self, item: &HostItem, demote: bool, anyway: bool) {
        let host = self.host_name(&item.host);
        let Some(client) = self.shell.network.client(&item.host) else { return };
        let (bar, item) = (self.clone(), item.clone());
        spawn_local(async move {
            match client.rotate_bot(&item.id, demote, anyway).await {
                Err(why) if why.code() == Some(&ErrorCode::BackgroundRunning) && !anyway => {
                    let what = why.detail().unwrap_or_default().to_owned();
                    let again = bar.clone();
                    bar.over.ask(Ask::Confirm {
                        heading: say("sidebar.rotate_anyway_heading", &[]),
                        body: say("sidebar.rotate_anyway_body", &[("what", what.as_str().into())]),
                        go: say("sidebar.rotate_anyway", &[]),
                        act: std::sync::Arc::new(move || again.rotate(&item, demote, true)),
                    });
                }
                Err(why) => bar.refused("rotate", &host, &why),
                Ok(()) => {}
            }
        });
    }

    pub fn move_to_group(&self, ids: Vec<String>, group: &str) {
        self.saved.change(|s| {
            let groups = s.chat_groups.get_or_insert_with(Default::default);
            groups.extend(ids.into_iter().map(|id| (id, group.to_owned())));
        });
    }

    /// New Group…: its name asked for; the chat given put in it.
    pub fn new_group(&self, chat: Option<String>) {
        let saved = self.saved;
        self.over.ask(Ask::Name {
            heading: say("new_session.new_group", &[]),
            label: say("common.name", &[]),
            value: String::new(),
            go: say("common.create", &[]),
            act: std::sync::Arc::new(move |typed| {
                if let Some(name) = row_menu::group_name(&typed) {
                    saved.change(|s| row_menu::create_group(s, name, chat.clone()));
                }
            }),
        });
    }

    /// Whether a group's one the settings hold (made, or a chat's put in it): those may be renamed and deleted.
    pub fn own_group(&self, group: &str) -> bool {
        !group.is_empty()
            && group != say("sidebar.desktop_group", &[])
            && self.saved.with_untracked(|s| {
                s.group_names.iter().flatten().any(|g| g == group) || s.chat_groups.iter().flatten().any(|(_, g)| g == group)
            })
    }

    pub fn rename_group(&self, old: String) {
        let saved = self.saved;
        self.over.ask(Ask::Name {
            heading: say("new_session.rename_group", &[]),
            label: say("common.name", &[]),
            value: old.clone(),
            go: say("common.rename", &[]),
            act: std::sync::Arc::new(move |typed| {
                if let Some(new) = row_menu::group_name(&typed).filter(|n| *n != old) {
                    saved.change(|s| row_menu::rename_group(s, &old, &new));
                }
            }),
        });
    }

    /// Delete Group: its chats in none, said with Undo.
    pub fn delete_group(&self, name: &str) {
        let before = self.saved.with_untracked(|s| GroupsBefore::of(s, name));
        self.saved.change(|s| row_menu::delete_group(s, name));
        let saved = self.saved;
        self.over.say_with(say("sidebar.group_deleted", &[("name", name.into())]), say("common.undo", &[]), move || {
            let before = before.clone();
            saved.change(|s| before.restore(s));
        });
    }

    /// Move to Trash…: asked first, saying whose trash.
    pub fn ask_trash(&self, facts: &RowFacts) {
        let item = facts.item.clone();
        let details = self.shell.network.read(|app| app.session(&item).map(TrashDetails::from_session)).unwrap_or_default();
        let (heading, body) = details.prompt(&facts.title, Some(&self.host_name(&item.host)));
        let bar = self.clone();
        self.over.ask(Ask::Confirm { heading, body, go: say("trash.move", &[]), act: std::sync::Arc::new(move || bar.trash(&item)) });
    }

    /// A chat moved to its host's trash: where it went said if there was no trash there to take it; the open chat, if
    /// it was this one, left for a new one on its host in its folder, with what's written in its box.
    fn trash(&self, item: &HostItem) {
        self.picks.update(|p| drop(p.clear()));
        let (title, cwd) = self
            .shell
            .network
            .read(|app| app.session(item).map(|c| (desktop::chat_title(c), c.cwd.clone().flatten())))
            .unwrap_or_default();
        let gone = item.clone();
        self.does(item, "delete", |c, id| async move { c.trash_chat(&id).await }, move |bar, kept| {
            if bar.shell.view.with_untracked(|v| v.selected_chat.as_ref() == Some(&gone)) {
                bar.begin(Start { host: gone.host.clone(), cwd, from: Some(gone), under: None });
            }
            if let Some(folder) = kept {
                bar.over.say(say("chat_notes.no_trash", &[("name", title.into()), ("folder", folder.into())]));
            }
        });
    }

    /// Delete, on a chat whose host isn't there: off the list till its host's back.
    pub fn hide(&self, item: &HostItem) {
        let updated = self.shell.network.read(|app| {
            app.hosts.remotes.get(&item.host)?.chats.iter().find(|c| c.id == item.id)?.updated.clone().flatten()?.as_f64()
        });
        let hidden = HiddenChat { updated, dead: Some(true), at: Some(client_core::rt::now()) };
        self.saved.change(|s| drop(s.hidden_remote.get_or_insert_with(Default::default).insert(item.id.clone(), hidden)));
        self.shell.view.update(|v| if v.selected_chat.as_ref() == Some(item) { v.selected_chat = None });
    }

    /// Of the chats picked, those that may be archived or trashed now, and those let be (busy where it matters, or
    /// their host isn't there).
    fn picked(&self, idle: bool) -> (Vec<HostItem>, Vec<HostItem>) {
        let picked = self.picks.with_untracked(|p| p.picked.clone());
        let facts = |i: &HostItem| self.shell.network.read(|app| RowFacts::read(app, i, 0));
        // (one gone from its host's list since: let go of)
        picked.into_iter().filter(|i| facts(i).is_some()).partition(|i| facts(i).is_some_and(|f| f.alive && !(idle && f.busy)))
    }

    /// Archive N Chats: every one picked, but those at a turn or whose host isn't there (left picked, said).
    pub fn archive_picked(&self) {
        let (go, left) = self.picked(true);
        go.iter().for_each(|item| self.archive(item, true));
        if !left.is_empty() {
            self.over.say(say("sidebar.bulk_left", &[("n", (left.len() as i64).into())]));
        }
        self.picks.update(|p| p.picked = left);
    }

    /// Move N Chats to Trash…: asked once.
    pub fn ask_trash_picked(&self) {
        let (go, _) = self.picked(false);
        if go.is_empty() {
            return;
        }
        let bar = self.clone();
        self.over.ask(Ask::Confirm {
            heading: say("sidebar.trash_n_heading", &[("n", (go.len() as i64).into())]),
            body: say("sidebar.trash_n_body", &[]),
            go: say("trash.move", &[]),
            act: std::sync::Arc::new(move || go.iter().for_each(|item| bar.trash(item))),
        });
    }

    fn nest(&self, item: &HostItem, under: String) {
        self.does(item, "nest", |c, id| async move { c.nest_chat(&id, &under).await }, |_, _| {});
    }

    /// Paste N Chats Here: those cut on this Bot's host put under it; the rest said, left cut.
    pub fn paste(&self, bot: &RowFacts) {
        let cut = self.picks.try_update(|p| std::mem::take(&mut p.cut)).unwrap_or_default();
        let (here, away): (Vec<_>, Vec<_>) = cut.into_iter().partition(|i| i.host == bot.item.host);
        here.iter().for_each(|item| self.nest(item, bot.item.id.clone()));
        if !away.is_empty() {
            self.elsewhere(away.len(), bot.bot.as_deref().unwrap_or(&bot.title));
        }
        self.picks.update(|p| p.cut = away);
    }

    fn elsewhere(&self, n: usize, bot: &str) {
        self.over.say(say("sidebar.paste_other_host", &[("n", (n as i64).into()), ("bot", bot.into())]));
    }

    /// The rows dragged let go of over a chat: put under it.
    pub fn drop_on(&self, target: &HostItem, name: &str, parents: &[HostItem]) {
        let dragged = self.dragged.try_update(std::mem::take).unwrap_or_default();
        let away = dragged.iter().filter(|i| i.host != target.host).count();
        if away > 0 {
            return self.elsewhere(away, name);
        }
        if row_menu::can_nest(&dragged, target, parents) {
            dragged.iter().for_each(|item| self.nest(item, target.id.clone()));
            self.picks.update(|p| drop(p.clear()));
        }
    }

    /// The rows dragged let go of over a group: put in it, one that's under another chat taken out from under it
    /// first.
    pub fn drop_in(&self, group: &str) {
        let dragged = self.dragged.try_update(std::mem::take).unwrap_or_default();
        let nested = |item: &HostItem| {
            self.shell.network.read(|app| {
                app.session(item).is_some_and(|s| {
                    let up = s.spawned_by.as_ref().and_then(Option::as_deref).or(s.fork_from.as_ref().and_then(Option::as_deref));
                    up.is_some_and(|p| !p.is_empty())
                })
            })
        };
        let (under, top): (Vec<_>, Vec<_>) = dragged.into_iter().partition(nested);
        for item in under {
            let (id, group) = (item.id.clone(), group.to_owned());
            self.does(&item, "nest", |c, id| async move { c.nest_chat(&id, "").await }, move |bar, _| bar.move_to_group(vec![id], &group));
        }
        if !top.is_empty() {
            self.move_to_group(top.into_iter().map(|i| i.id).collect(), group);
        }
        self.picks.update(|p| drop(p.clear()));
    }

    /// A host deactivated or activated, on every page of this account's.
    pub fn deactivate(&self, key: &str, name: &str, off: bool) {
        self.saved.change(|s| {
            let hosts = s.deactivated_hosts.get_or_insert_with(Default::default);
            if off { hosts.insert(key.to_owned()) } else { hosts.remove(key) };
        });
        self.over.say(say(if off { "hosts.now_deactivated" } else { "hosts.now_activated" }, &[("host", name.into())]));
    }
}
