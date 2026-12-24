//! ☰'s app dialogs, the one way every window has them (Baude's, Record's: C-780): Changelog (the build's commits,
//! the first CHANGELOG_FIRST, Show more for the rest), Mesh (each machine with its apps' versions, Update, Rename…,
//! Remove), and Restart Daemon (this machine's host restarted once nothing runs, said in a toast). What frames them,
//! and how a rename, a removal or a restart's details are asked, is the window's own (AppDialogsHost).

use client_core::{copy::say, mesh_versions, prefs, restart};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::{
    prefs_kit::{self as kit, Look},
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
    /// What a host's restart now waits for (an update's), where the window shows it; else nothing.
    fn ad_waiting_for(&mut self, _key: String, _state: client_core::wire::types::RestartState, _cx: &mut Context<Self>) {}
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
        return gpui_kit::spinner::Spinner::new().into_any_element();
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

/// Mesh's body (each machine, its apps' versions, its Update, Rename… and Remove) and its header's end (Update All,
/// while any can be updated).
pub fn mesh_body<H: AppDialogsHost>(this: &mut H, look: Look, cx: &mut Context<H>) -> (AnyElement, Vec<AnyElement>) {
    let got = this.res_network().read(mesh_versions::machines);
    let mut groups: Vec<AnyElement> = vec![];
    let mut update_all = false;
    match got {
        None => groups.push(kit::dim(say("mesh_versions.none", &[]), look).into_any_element()),
        Some((newest, machines)) => {
            update_all = machines.iter().any(mesh_versions::Machine::can_update);
            for m in machines {
                let mut suffix = kit::row().gap(px(6.));
                if m.can_update() {
                    let m2 = m.clone();
                    suffix = suffix.child(
                        kit::text_button(SharedString::from(format!("update-{}", m.id)), say("update_bar.update", &[]))
                            .on_click(cx.listener(move |this, _, _, cx| mesh_update(this, &m2, cx))),
                    );
                }
                if let Some(key) = m.key.clone() {
                    let (k1, k2) = (key.clone(), key.clone());
                    let label = m.name.clone();
                    suffix = suffix
                        .child(
                            kit::round_button(SharedString::from(format!("rename-{key}")), "✎")
                                .on_click(cx.listener(move |this, _, window, cx| this.ad_rename_host(k1.clone(), window, cx))),
                        )
                        .child(
                            kit::round_button(SharedString::from(format!("remove-{key}")), "🗑").on_click(cx.listener(
                                move |this, _, window, cx| this.ad_remove_host(k2.clone(), label.clone(), window, cx),
                            )),
                        );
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
                // (behind, with the newer version there already: what it waits for, and Details for what that is)
                if let (Some(said), Some(state), Some(key)) = (m.waiting_said(), m.waiting.clone(), m.ask.clone()) {
                    g = g.child(
                        kit::row()
                            .gap(px(8.))
                            .child(kit::dim(said, look).flex_1())
                            .child(
                                kit::text_button(
                                    SharedString::from(format!("waiting-{}", m.id)),
                                    say("hosts.restart_details", &[]),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ad_waiting_for(key.clone(), state.clone(), cx)
                                })),
                            ),
                    );
                }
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
                        for m in machines.iter().filter(|m| m.can_update()) {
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
    this.res_call_host::<_, client_core::wire::types::Updating>(&key, mesh_versions::update_msg(), cx, move |this, reply, cx| {
        let (said, state) = mesh_versions::update_said(&reply, &name);
        this.ad_toast(said, None, 6, cx);
        if let Some(state) = state {
            this.ad_waiting_for(k.clone(), state, cx);
        }
    });
}

// ---- Restart Daemon

/// ☰ → Restart Daemon: this machine's host restarted once nothing runs (an older one asked to quit then), what it's
/// waiting for said in a toast with its Details; what went wrong said.
pub fn restart_daemon<H: AppDialogsHost>(this: &mut H, cx: &mut Context<H>) {
    let Some(key) = this.res_network().read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone())) else {
        this.ad_toast(say("hosts.daemon_restarted", &[]), None, 3, cx);
        return;
    };
    let k = key.clone();
    let client = this.res_network().client(&key);
    let task = this.res_runtime().spawn(async move { restart::send_restart(client, &restart::restart_msg(false)).await });
    cx.spawn(async move |weak, cx| {
        let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
        let _ = weak.update(cx, |this, cx| {
            match reply {
                Ok(Ok(_)) => {}
                Ok(Err(err)) if err.code == Some(restart::UNSUPPORTED) => {
                    cx.spawn(async move |weak, cx| {
                        let mut restart = restart::OlderRestart::default();
                        loop {
                            let Ok(task) = weak.update(cx, |this, _| {
                                let client = this.res_network().client(&k);
                                this.res_runtime().spawn(async move {
                                    restart::send_quit(client, &restart::older_msg(false)).await
                                })
                            }) else { break };
                            let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
                            let next = restart.reply(reply, |n| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.ad_toast(say("hosts.restart_waiting", &[("n", n.into())]), None, 3, cx);
                                });
                            });
                            match next {
                                Ok(Some(delay)) => cx.background_executor().timer(delay).await,
                                Ok(None) => break,
                                Err(why) => {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.ad_toast(say("hosts.restart_failed", &[("why", why.into())]), None, 3, cx);
                                    });
                                    break;
                                }
                            }
                        }
                    })
                    .detach();
                    return;
                }
                Ok(Err(err)) => {
                    this.ad_toast(say("hosts.restart_failed", &[("why", err.error.into())]), None, 3, cx);
                    return;
                }
                Err(why) => {
                    this.ad_toast(say("hosts.restart_failed", &[("why", why.into())]), None, 3, cx);
                    return;
                }
            }
            let state = this.res_network().read(|app| {
                app.hosts.remotes.get(&k).and_then(|r| r.info.as_ref()).and_then(|i| i.restart.clone().flatten())
            });
            if let Some(said) = state.as_ref().and_then(|s| restart::said(s, None)) {
                this.ad_toast(said, Some(k.clone()), 10, cx);
            }
            cx.notify();
        });
    })
    .detach();
}
