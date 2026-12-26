//! ☰'s app dialogs, the one way every window has them (Baude's, Record's: C-780): Changelog (the build's commits,
//! the first CHANGELOG_FIRST, Show more for the rest), Mesh (each machine with its apps' versions, Update, Rename…,
//! Remove), and Restart Daemon (this machine's host restarted once nothing runs, said in a toast). What frames them,
//! and how a rename, a removal or a restart's details are asked, is the window's own (AppDialogsHost).

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use client_core::{copy::say, mesh_versions, prefs, restart, restart_status, state::HostItem};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, RenderImage, SharedString, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::menu::{DropdownMenu as _, PopupMenuItem};

use crate::{
    prefs_kit::{self as kit, Look, Response},
    resources::ResourcesHost,
};

/// A window with ☰'s app dialogs: its toasts, and what Mesh's buttons and a restart's details ask of it.
pub trait AppDialogsHost: ResourcesHost {
    /// said in a toast for secs; with a host's key, a Details button showing what its restart waits for.
    fn ad_toast(&mut self, said: String, waiting: Option<String>, secs: u64, cx: &mut Context<Self>);
    /// The Changelog dialog opened at commit (Mesh's commits are links to it).
    fn ad_open_changelog(&mut self, commit: Option<String>, cx: &mut Context<Self>);
    /// Mesh's Rename… on a host: its alias asked for (network.rename).
    fn ad_rename_host(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>);
    /// Mesh's Remove on a host: asked first (network.remove).
    fn ad_remove_host(&mut self, key: String, label: String, window: &mut Window, cx: &mut Context<Self>);
    /// A host's restart dialog (restart_dialog) opened: what its restart waits for, and Force Restart.
    fn ad_restart_host(&mut self, key: String, cx: &mut Context<Self>);
    /// That dialog closed.
    fn ad_restart_close(&mut self, cx: &mut Context<Self>);
    /// What's shown of hosts' restarts now, which are asked where they stand while it is (watch_restarts).
    fn ad_restarts_shown(&self) -> RestartsShown;
    /// What the window keeps of the restarts it shows.
    fn ad_restarts(&mut self) -> &mut Restarts;
    /// The restart of the host at key asked for: a pause this window keeps with no dialog open (a See Thread's) goes.
    fn ad_unpause(&mut self, _key: &str) {}
    /// Whether the window opens chats: See Thread on the dialog's rows.
    fn ad_sees_chats(&self) -> bool {
        false
    }
    /// A Bot's picture as the window has it already, by its chat and its picture's stamp.
    fn ad_bot_picture(&self, _bot: &HostItem, _stamp: &str) -> Option<Arc<RenderImage>> {
        None
    }
    fn ad_see_chat(&mut self, _chat: HostItem, _window: &mut Window, _cx: &mut Context<Self>) {}
}

/// What a window keeps of the restarts it shows.
#[derive(Default)]
pub struct Restarts {
    /// The watch_restarts going on now: one at a time, each opened taking the last's place.
    watch: u64,
    /// Hosts asked to update from Mesh whose restarts wait, theirs to be shown once the one up is closed.
    next: VecDeque<String>,
    /// Bots' pictures fetched for the rows, by the Bot's chat and its picture's stamp (None: being fetched, or none).
    pictures: BTreeMap<(HostItem, String), Option<Arc<RenderImage>>>,
}

impl Restarts {
    /// The host at key, asked to update while from was shown, says its restart waits, with shown up now: whether its
    /// restart dialog opens now. Not over another host's, Update All's: it's next then; nor once what it was asked
    /// from is closed (Mesh says it too).
    fn waits(&mut self, key: &str, from: &RestartsShown, shown: &RestartsShown) -> bool {
        match shown {
            RestartsShown::Of(up) => {
                if *from == RestartsShown::All && up != key && !self.next.iter().any(|k| k == key) {
                    self.next.push_back(key.to_owned());
                }
                false
            }
            shown => shown == from,
        }
    }

    /// The host whose restart dialog opens now, with shown up: the next waiting, once the last's is closed and Mesh is
    /// back. None wait once Mesh is closed too.
    fn next(&mut self, shown: &RestartsShown) -> Option<String> {
        match shown {
            RestartsShown::None => {
                self.next.clear();
                None
            }
            RestartsShown::All => self.next.pop_front(),
            RestartsShown::Of(_) => None,
        }
    }
}

/// Whose restarts a window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestartsShown {
    None,
    /// The restart dialog, of the host with this key.
    Of(String),
    /// Mesh: every host's.
    All,
}

/// The hosts whose restarts are shown asked where they stand (client_core::restart_status), now and every
/// mesh_versions::LOOK_S till none is. Started as Mesh or a restart dialog opens or comes back to the front.
pub fn watch_restarts<H: AppDialogsHost>(this: &mut H, cx: &mut Context<H>) {
    let restarts = this.ad_restarts();
    restarts.watch += 1;
    let mine = restarts.watch;
    cx.spawn(async move |weak, cx| {
        loop {
            let shown = weak.update(cx, |this, cx| {
                if this.ad_restarts().watch != mine {
                    return false;
                }
                let shown = this.ad_restarts_shown();
                if let Some(key) = this.ad_restarts().next(&shown) {
                    this.ad_restart_host(key, cx);
                    return false;
                }
                let network = this.res_network().clone();
                let keys = match shown {
                    RestartsShown::None => return false,
                    RestartsShown::Of(key) => vec![key],
                    RestartsShown::All => network.read(restart_status::askable),
                };
                for key in keys {
                    let network = network.clone();
                    let looked = this.res_runtime().spawn(async move { restart_status::look(&network, &key).await });
                    cx.spawn(async move |weak, cx| {
                        let _ = looked.await;
                        let _ = weak.update(cx, |this, cx| {
                            fetch_pictures(this, cx);
                            cx.notify();
                        });
                    })
                    .detach();
                }
                true
            });
            if !shown.unwrap_or(false) {
                return;
            }
            cx.background_executor().timer(std::time::Duration::from_secs(mesh_versions::LOOK_S)).await;
        }
    })
    .detach();
}

// ---- Changelog

/// The history belongs to this dialog only. A late reply cannot replace a newer dialog.
#[derive(Clone, Debug, Default)]
pub struct Changelog(std::sync::Arc<std::sync::OnceLock<(String, Vec<prefs::Commit>)>>);

impl Changelog {
    pub fn load<H: 'static>(commit: Option<String>, cx: &mut Context<H>) -> Self {
        let log = Self::default();
        let slot = log.0.clone();
        let read = cx.background_executor().spawn(async move {
            let commit = commit.or_else(prefs::started);
            let subtitle = prefs::version(commit.as_deref())
                .map(|(s, m)| say("changelog.version_made", &[("commit", s.into()), ("made", prefs::made_when(m).into())]))
                .unwrap_or_default();
            (subtitle, prefs::changelog(commit.as_deref()))
        });
        cx.spawn(async move |host, cx| {
            let result = read.await;
            let _ = slot.set(result);
            let _ = host.update(cx, |_, cx| cx.notify());
        }).detach();
        log
    }

    pub fn title(&self) -> (String, String) {
        (say("changelog.title", &[]), self.0.get().map(|s| s.0.clone()).unwrap_or_default())
    }
}

/// Changelog's body: the commits up to commit (all, or the first CHANGELOG_FIRST and Show more, which show_all
/// answers), each with when it was made.
pub fn changelog_body<H: 'static>(
    log: &Changelog,
    all: bool,
    look: Look,
    cx: &mut Context<H>,
    show_all: impl Fn(&mut H, &mut Context<H>) + 'static,
) -> AnyElement {
    let Some((_, entries)) = log.0.get() else {
        return kit::column().flex_1().items_center().justify_center().child(gpui_kit::spinner::Spinner::new()).into_any_element();
    };
    let shown = prefs::changelog_shown(entries.len(), all);
    let mut rows: Vec<AnyElement> = entries[..shown]
        .iter()
        .map(|c| {
            let hash = c.short.clone();
            kit::action_row(c.subject.clone(), Some(prefs::made_when(c.made).into()), vec![], vec![], look)
                .id(SharedString::from(format!("changelog-{hash}")))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(hash.clone()).build(window, cx))
                .into_any_element()
        })
        .collect();
    if shown < entries.len() {
        rows.push(
            kit::row()
                .id("changelog-more")
                .w_full()
                .min_h(px(kit::ROW_MIN_H))
                .justify_center()
                .cursor_pointer()
                .child(say("meta.show_more", &[("n", (entries.len() - shown).into())]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    show_all(this, cx);
                    cx.notify();
                }))
                .into_any_element(),
        );
    }
    if entries.is_empty() {
        rows.push(kit::action_row(say("changelog.empty", &[]), None, vec![], vec![], look).into_any_element());
    }
    kit::column()
        .id("changelog-body")
        .overflow_y_scroll()
        .px(px(32.))
        .py(px(24.))
        .child(kit::group(None, None, rows, look))
        .into_any_element()
}

// ---- Mesh

/// The pictures of the Bots on the restart dialog's rows that the window hasn't, each asked of its Bot's own host.
fn fetch_pictures<H: AppDialogsHost>(this: &mut H, cx: &mut Context<H>) {
    let RestartsShown::Of(key) = this.ad_restarts_shown() else { return };
    let rows = this.res_network().read(|app| restart_status::dialog(app, &key)).rows.unwrap_or_default();
    for bot in rows.into_iter().filter_map(|row| row.bot) {
        let Some(stamp) = bot.picture else { continue };
        if this.ad_bot_picture(&bot.chat, &stamp).is_some() {
            continue;
        }
        let Some(client) = this.res_network().client(&bot.chat.host) else { continue };
        let (at, id) = ((bot.chat.clone(), stamp), bot.chat.id);
        if this.ad_restarts().pictures.contains_key(&at) {
            continue;
        }
        this.ad_restarts().pictures.insert(at.clone(), None);
        let fetched = this.res_runtime().spawn(async move { crate::skin::decode(&client.bot_picture(&id).await.ok().flatten()?) });
        cx.spawn(async move |weak, cx| {
            let picture = fetched.await.ok().flatten();
            let _ = weak.update(cx, |this, cx| {
                this.ad_restarts().pictures.insert(at, picture);
                cx.notify();
            });
        })
        .detach();
    }
}

/// Mesh's body (each machine, its apps' versions, its Update, Rename… and Remove) and its header's end (Update All,
/// while any can be updated).
pub fn mesh_body<H: AppDialogsHost>(this: &mut H, look: Look, cx: &mut Context<H>) -> (AnyElement, Vec<AnyElement>) {
    let got = this.res_network().read(mesh_versions::machines);
    let mut groups: Vec<AnyElement> = vec![];
    let mut update_all = false;
    match got {
        None => groups.push(kit::dim(say("mesh_versions.none", &[]), look).into_any_element()),
        Some((newest, machines)) => {
            update_all = machines.iter().any(|m| m.mine && m.can_update());
            let grouped = this.res_network().read(|app| mesh_versions::grouped(app, machines));
            // (whose they are, said once anybody's an operator)
            let told_apart = grouped.iter().any(|(person, _)| person.is_some());
            let rows = grouped.into_iter().flat_map(|(person, machines)| {
                let mut heading = told_apart.then_some(person);
                machines.into_iter().map(move |m| (heading.take(), m))
            });
            for (heading, m) in rows {
                if let Some(person) = heading {
                    groups.push(match &person {
                        Some(p) => kit::row().gap(px(8.)).child(crate::faces::person(p, 24.)).child(div().text_size(px(17.)).font_weight(gpui::FontWeight::BOLD).child(client_core::operators::named(p))).into_any_element(),
                        None => div().text_size(px(17.)).font_weight(gpui::FontWeight::BOLD).child(say("operators.no_operator", &[])).into_any_element(),
                    });
                }
                let mut suffix = kit::row().gap(px(6.));
                // (what I may do on another's)
                if let Some(level) = m.level.filter(|_| !m.mine) {
                    suffix = suffix.child(
                        div()
                            .id(SharedString::from(format!("level-{}", m.id)))
                            .text_color(look.dim)
                            .child(level.named())
                            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(level.means()).build(window, cx)),
                    );
                }
                if m.claimable {
                    let id = m.id.clone();
                    suffix = suffix.child(
                        kit::text_button(SharedString::from(format!("claim-{id}")), say("operators.claim", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| crate::operators_ui::claim(this, id.clone(), cx))),
                    );
                }
                if m.can_update() {
                    let m2 = m.clone();
                    suffix = suffix.child(
                        kit::text_button(SharedString::from(format!("update-{}", m.id)), say("update_bar.update", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| mesh_update(this, &m2, cx))),
                    );
                }
                if let Some(key) = m.ask.clone().filter(|_| m.can_restart()) {
                    suffix = suffix.child(
                        kit::text_button(SharedString::from(format!("restart-{}", m.id)), say("mesh_versions.restart", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| this.ad_restart_host(key.clone(), cx))),
                    );
                }
                if let Some(key) = m.key.clone() {
                    suffix = suffix.child(host_menu(key, m.name.clone(), cx));
                }
                let rows: Vec<AnyElement> =
                    m.rows().into_iter().map(|(title, code)| version_row(&title, &code, &newest, look, cx)).collect();
                let mut g = kit::column().gap(px(8.)).when(m.down.is_some(), |g| g.opacity(0.5));
                g = g.child(
                    kit::row()
                        .gap(px(8.))
                        .child(div().flex_1().font_weight(gpui::FontWeight::BOLD).child(m.name.clone()))
                        .child(suffix),
                );
                if let Some(down) = &m.down {
                    g = g.child(kit::dim(down.clone(), look));
                }
                if !rows.is_empty() {
                    g = g.child(kit::boxed(rows, look));
                }
                // (its update waiting, and for what: restart_status.rs)
                g = g.children(m.restart.iter().map(|line| kit::dim(line.clone(), look)));
                groups.push(g.into_any_element());
            }
        }
    }
    let end: Vec<AnyElement> = update_all
        .then(|| {
            kit::dialog_suggested("update-all", say("mesh_versions.update_all", &[]))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some((_, machines)) = this.res_network().read(mesh_versions::machines) {
                        for m in machines.iter().filter(|m| m.mine && m.can_update()) {
                            mesh_update(this, m, cx);
                        }
                    }
                }))
                .into_any_element()
        })
        .into_iter()
        .collect();
    let body = kit::column().id("mesh-body").overflow_y_scroll().px(px(32.)).py(px(24.)).gap(px(24.)).children(groups);
    (body.into_any_element(), end)
}

/// A host's ⋮: Rename, Remove (another machine's).
fn host_menu<H: AppDialogsHost>(key: String, name: String, cx: &mut Context<H>) -> impl IntoElement + use<H> {
    let owner = cx.entity().downgrade();
    kit::icon_button(SharedString::from(format!("more-{key}")), "adwaita/view-more-symbolic.svg", say("chat_header.menu", &[]))
        .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |menu, _, _| {
            let (rename, remove) = (owner.clone(), owner.clone());
            let (k1, k2, name) = (key.clone(), key.clone(), name.clone());
            menu.item(PopupMenuItem::new(say("common.rename", &[])).on_click(move |_, window, cx| {
                let _ = rename.update(cx, |this, cx| this.ad_rename_host(k1.clone(), window, cx));
            }))
            .item(PopupMenuItem::new(say("common.remove", &[])).on_click(move |_, window, cx| {
                let _ = remove.update(cx, |this, cx| this.ad_remove_host(k2.clone(), name.clone(), window, cx));
            }))
        })
}

/// One app's version on a machine: its name, its commit (a link to the Changelog there), and how it stands.
fn version_row<H: AppDialogsHost>(
    title: &str,
    code: &mesh_versions::Code,
    newest: &mesh_versions::Newest,
    look: Look,
    cx: &mut Context<H>,
) -> AnyElement {
    let (kind, said) = mesh_versions::standing(code, newest);
    let commit: AnyElement = match &code.commit {
        Some(c) => {
            let c2 = c.clone();
            div()
                .id(SharedString::from(format!("commit-{title}-{c}")))
                .font_family("monospace")
                .text_color(look.accent)
                .cursor_pointer()
                .child(c.chars().take(7).collect::<String>())
                .on_click(cx.listener(move |this, _, _, cx| this.ad_open_changelog(Some(c2.clone()), cx)))
                .into_any_element()
        }
        None => kit::dim(say("updates.version_unknown", &[]), look).into_any_element(),
    };
    let standing = div()
        .w(px(130.))
        .text_right()
        .text_color(if kind == "newest" { look.dim } else { look.warning })
        .child(said);
    kit::row()
        .w_full()
        .px(px(12.))
        .py(px(5.))
        .gap(px(12.))
        .child(div().flex_1().truncate().child(title.to_owned()))
        .child(commit)
        .child(standing)
        .into_any_element()
}

/// Mesh's Update on a machine: its host asked to update, what it said in a toast, what its restart waits for shown.
pub fn mesh_update<H: AppDialogsHost>(this: &mut H, m: &mesh_versions::Machine, cx: &mut Context<H>) {
    let Some(key) = m.ask.clone() else { return };
    update_host(this, key, m.name.clone(), cx);
}

/// The host at key, called name, asked to update.
pub fn update_host<H: AppDialogsHost>(this: &mut H, key: String, name: String, cx: &mut Context<H>) {
    let k = key.clone();
    let from = this.ad_restarts_shown();
    this.res_call_host::<_, client_core::wire::types::Updating>(&key, mesh_versions::update_msg(), cx, move |this, reply, cx| {
        let (said, waits) = mesh_versions::update_said(&reply, &name);
        this.ad_toast(said, None, 6, cx);
        if waits {
            update_waits(this, k.clone(), &from, cx);
        }
    });
}

/// The host at key, asked to update while from was shown, says its restart waits: its restart dialog, now or in turn.
pub fn update_waits<H: AppDialogsHost>(this: &mut H, key: String, from: &RestartsShown, cx: &mut Context<H>) {
    let shown = this.ad_restarts_shown();
    if this.ad_restarts().waits(&key, from, &shown) {
        this.ad_restart_host(key, cx);
    }
}

// ---- A host's restart

/// A host's restart dialog, this machine's or another's: the version waiting, what holds the restart or one forced
/// would stop (See Thread on a chat's), Restart (once nothing's running) and Force Restart (now). Read from
/// client_core::restart_status, as Mesh's lines are.
pub fn restart_dialog<H: AppDialogsHost>(this: &mut H, key: &str, look: Look, cx: &mut Context<H>) -> AnyElement {
    let dialog = this.res_network().read(|app| restart_status::dialog(app, key));
    let list = dialog.rows.map(|rows| {
        let rows: Vec<AnyElement> = if rows.is_empty() {
            let nothing = say("hosts.restart_nothing", &[]);
            vec![div().py(px(12.)).flex().justify_center().text_color(look.dim).child(nothing).into_any_element()]
        } else {
            rows.into_iter().enumerate().map(|(i, b)| blocker_row(this, i, b, key, look, cx)).collect()
        };
        div().id("wait-list").max_h(px(320.)).overflow_y_scroll().child(kit::boxed(rows, look))
    });
    let lines = dialog.lines.into_iter().map(|line| kit::dim(line, look).w_full().text_center());
    let extra = kit::column().gap(px(8.)).children(lines).children(list);
    let mut responses = vec![
        kit::response("wait-cancel", say(if dialog.can { "common.cancel" } else { "common.close" }, &[]), Response::Plain)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.ad_restart_close(cx)))
            .into_any_element(),
    ];
    if dialog.can {
        for (id, label, kind, now) in [
            ("wait-force", "hosts.force_restart", Response::Destructive, true),
            ("wait-restart", "shared_settings.restart", Response::Suggested, false),
        ] {
            let key = key.to_owned();
            responses.push(
                kit::response(id, say(label, &[]), kind)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ad_restart_close(cx);
                        restart_host(this, &key, now, cx);
                    }))
                    .into_any_element(),
            );
        }
    }
    kit::alert("waiting-for", dialog.heading, None, Some(extra.into_any_element()), responses, 560., look).into_any_element()
}

/// One thing that holds a restart: its icon or its Bot's picture, its name (what it runs in its tooltip).
fn blocker_row<H: AppDialogsHost>(
    this: &mut H,
    i: usize,
    b: restart_status::Blocker,
    key: &str,
    look: Look,
    cx: &mut Context<H>,
) -> AnyElement {
    let prefix = match &b.bot {
        Some(bot) => {
            let picture = bot.picture.as_ref().and_then(|stamp| {
                let had = this.ad_bot_picture(&bot.chat, stamp);
                had.or_else(|| this.ad_restarts().pictures.get(&(bot.chat.clone(), stamp.clone())).cloned().flatten())
            });
            crate::faces::bot_face(&bot.name, picture, 20.)
        }
        None => kit::icon(kit::icon_path(b.icon), 16.)
            .text_color(if b.waiting { look.warning } else { look.fg })
            .into_any_element(),
    };
    let see = b.session.filter(|_| this.ad_sees_chats()).map(|id| {
        let chat = HostItem { host: b.host.unwrap_or_else(|| key.to_owned()), id };
        kit::text_button(SharedString::from(format!("see-{i}")), say("hosts.see_thread", &[]))
            .on_click(cx.listener(move |this, _, window, cx| this.ad_see_chat(chat.clone(), window, cx)))
            .into_any_element()
    });
    // (one line each, cut where it's too long, as GTK's: P489-1)
    let title = div().truncate().child(b.title).into_any_element();
    let tip = b.tip;
    div()
        .id(SharedString::from(format!("blocker-{i}")))
        .child(kit::action_row_el("", Some(title), vec![prefix], see.into_iter().collect(), look))
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .into_any_element()
}

/// The name of the host at key, said where there's more than one.
fn named<H: AppDialogsHost>(this: &H, key: &str) -> Option<String> {
    this.res_network().read(|app| {
        let remotes = &app.hosts.remotes;
        (remotes.len() > 1).then(|| remotes.get(key).and_then(|r| r.label()).unwrap_or(key).to_owned())
    })
}

/// What's said of the host at key, after its name where there's more than one.
pub fn on_host<H: AppDialogsHost>(this: &H, key: &str, said: String) -> String {
    match named(this, key) {
        Some(host) => say("hosts.restart_on", &[("host", host.into()), ("said", said.into())]),
        None => said,
    }
}

/// The host at key asked to restart, now or once nothing's running: what it does said in a toast (what it waits for,
/// with its Details), or why it won't. A busy one on older code, which keeps no restart, is asked again till it's idle.
pub fn restart_host<H: AppDialogsHost>(this: &mut H, key: &str, now: bool, cx: &mut Context<H>) {
    this.ad_unpause(key);
    let host = named(this, key);
    let key = key.to_owned();
    cx.spawn(async move |weak, cx| {
        let mut said = false;
        loop {
            let Ok(asked) = weak.update(cx, |this, _| {
                let client = this.res_network().client(&key);
                this.res_runtime().spawn(async move { restart::ask(client, now).await })
            }) else {
                return;
            };
            let took = asked.await.unwrap_or_else(|e| Err(e.to_string()));
            let again = matches!(took, Ok(restart::Took::AskAgain(_)));
            if !(again && said) {
                said = true;
                let _ = weak.update(cx, |this, cx| {
                    let (text, waits) = match &took {
                        Ok(took) => (took.said(host.as_deref()), matches!(took, restart::Took::Kept(_)).then(|| key.clone())),
                        Err(why) => {
                            let failed = say("hosts.restart_failed", &[("why", why.as_str().into())]);
                            (on_host(this, &key, failed), None)
                        }
                    };
                    this.ad_toast(text, waits, 10, cx);
                    cx.notify();
                });
            }
            if !again {
                return;
            }
            cx.background_executor().timer(restart::OLDER_AGAIN).await;
        }
    })
    .detach();
}

/// ☰ → Restart Daemon: this machine's host restarted once nothing runs.
pub fn restart_daemon<H: AppDialogsHost>(this: &mut H, cx: &mut Context<H>) {
    match this.res_network().read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone())) {
        Some(key) => restart_host(this, &key, false, cx),
        None => this.ad_toast(say("hosts.daemon_restarted", &[]), None, 3, cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_alls_restarts_open_one_after_another() {
        let (mut r, mesh) = (Restarts::default(), RestartsShown::All);
        let of = |k: &str| RestartsShown::Of(k.into());
        assert!(r.waits("a", &mesh, &mesh));
        assert!(!r.waits("b", &mesh, &of("a")));
        assert!(!r.waits("b", &mesh, &of("a")));
        assert!(!r.waits("c", &mesh, &of("a")));
        assert_eq!(r.next(&of("a")), None);
        assert_eq!(r.next(&mesh).as_deref(), Some("b"));
        assert_eq!(r.next(&mesh).as_deref(), Some("c"));
        assert_eq!(r.next(&mesh), None);
        // (Mesh closed: the rest are let go)
        assert!(!r.waits("b", &mesh, &of("a")));
        assert_eq!(r.next(&RestartsShown::None), None);
        assert_eq!(r.next(&mesh), None);
        // (asked from Mesh, closed by the time it's answered; one host's own Update pressed outside Mesh)
        assert!(!r.waits("a", &mesh, &RestartsShown::None));
        assert!(r.waits("a", &RestartsShown::None, &RestartsShown::None));
    }
}
