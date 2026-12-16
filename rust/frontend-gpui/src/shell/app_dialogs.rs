//! The dialogs over the GPUI window (as the Python app's): Changelog, Mesh (Update, Rename, Remove), Waiting For,
//! Send Feedback (its Capture bar and Mark regions), Bot Settings, a chat's Access, Add Subscription and the account
//! forms with their sign-in card, the alerts; ☰'s app section (Restart Baude, Restart Daemon, Quit Baude, Copy
//! Transcript for an Issue, Open in Record, Read-only session); the toasts.

use std::{sync::Arc, time::Duration};

use client_core::{
    access_rules as ar, bot_settings,
    copy::say,
    feedback, host_filter, mesh_versions, prefs, restart,
    subscriptions::{self as subs, AddWords, SignIn, SignInCard, SignInEvent, Source},
    transcript_report,
};
use gpui::{
    AnyElement, AppContext, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_kit::{Disableable, input::Input};

use super::{
    Shell,
    area::{AccountForm, AlertAction, Choice, DRAFT, FormKind, Overlay, ToastAction},
    prefs_kit::{self as kit, Look, Response},
};

impl Shell {
    /// What's over the window, drawn (the Settings dialog first, others over it), then the toasts.
    pub(super) fn area_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if let Some(package) = self.pending_theme.take() {
            self.set_theme(package, window, cx);
        }
        if let Some(scene) = self.pending_scene.take() {
            self.backdrop = None;
            self.scene_frame = None;
            if let Some(path) = scene {
                self.start_scene(path, window, cx);
            }
        }
        let look = Look::of(cx);
        let mut out = vec![];
        for i in 0..self.area.overlays.len() {
            let el = match &self.area.overlays[i] {
                Overlay::Settings => self.settings_dialog(window, cx),
                Overlay::Palette => self.palette_view(look, cx),
                Overlay::TranscriptSearch => self.transcript_search_view(look, cx),
                Overlay::Changelog { .. } => self.changelog_view(i, look, cx),
                Overlay::Mesh => self.mesh_view(look, cx),
                Overlay::WaitingFor { .. } => self.waiting_view(i, look, cx),
                Overlay::Feedback => self.feedback_view(look, window, cx),
                Overlay::MarkRegions { .. } => self.regions_view(i, look, cx),
                Overlay::BotSettings { .. } => self.bot_view(i, look, cx),
                Overlay::ChatAccess { .. } => self.chat_access_view(i, look, cx),
                Overlay::AddKind { .. } => self.add_kind_view(i, look, cx),
                Overlay::AccountForm(_) => self.form_view(i, look, cx),
                Overlay::OpenRouter(_) => self.openrouter_view(i, look, cx),
                Overlay::Alert { .. } => self.alert_view(i, look, cx),
                Overlay::Circumvent { .. } => self.circumvent_view(i, look, cx),
                Overlay::Bookmark(_) => self.bookmark_view(i, look, cx),
                Overlay::Update(_) => self.update_dialog_view(i, look, cx),
                Overlay::GroupEditor { .. } => self.group_view(i, look, cx),
                Overlay::MeshRename { .. } => self.mesh_rename_view(i, look, cx),
                Overlay::RowRename { .. } | Overlay::NewGroup { .. } | Overlay::RenameGroup { .. } | Overlay::AddHost { .. } => self.row_entry_view(i, look, cx),
                Overlay::HostFolder { .. } => self.host_folder_view(i, look, cx),
            };
            // (the dialog on top a tab group of its own, which Tab and Shift+Tab keep to: dialog_tab)
            let top = i + 1 == self.area.overlays.len();
            // (occluding: the wheel and the pointer over a dialog (Settings' pages) go to it, never to the window under it)
            let el = div()
                .absolute()
                .inset_0()
                .occlude()
                .when(top, |d| d.track_focus(&self.overlay_focus).tab_group())
                .child(el)
                .into_any_element();
            out.push(el);
        }
        // (a dialog opened with nothing focused: focus put in it, so its keys reach it)
        if !self.area.overlays.is_empty() && window.focused(cx).is_none() {
            window.focus(&self.overlay_focus, cx);
        }
        if !self.area.toasts.is_empty() {
            let mut col = kit::column().gap(px(8.)).items_center();
            let toasts: Vec<(String, Option<(String, ToastAction)>)> = self
                .area
                .toasts
                .iter()
                .map(|t| (t.text.clone(), t.button.clone()))
                .collect();
            for (i, (text, button)) in toasts.into_iter().enumerate() {
                let b = button.map(|(label, action)| {
                    kit::text_button(SharedString::from(format!("toast-{i}")), label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toast_action(action.clone(), window, cx)
                        }))
                        .into_any_element()
                });
                col = col.child(kit::toast(text, b));
            }
            out.push(
                div()
                    .absolute()
                    .bottom(px(24.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(col)
                    .into_any_element(),
            );
        }
        out
    }

    /// Tab (forward) or Shift+Tab: with a dialog open, the next of its own stops in its tab order, round from the
    /// last to the first (libadwaita's dialogs, widgets.dialog_tabs); else the window's next stop, as Root's Tab.
    pub(super) fn dialog_tab(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = |window: &mut Window, cx: &mut Context<Self>| {
            if forward {
                window.focus_next(cx)
            } else {
                window.focus_prev(cx)
            }
        };
        if self.area.overlays.is_empty() {
            step(window, cx);
            return;
        }
        // (the window's stops walked till one inside the dialog: its own come in its tab_index order)
        for _ in 0..512 {
            step(window, cx);
            if self.overlay_focus.contains_focused(window, cx)
                && !self.overlay_focus.is_focused(window)
            {
                cx.notify();
                return;
            }
        }
        window.focus(&self.overlay_focus, cx);
    }

    fn toast_action(&mut self, action: ToastAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            ToastAction::OpenUrl(url) => cx.open_url(&url),
            ToastAction::OpenFolder(path) => cx.open_url(&format!("file://{}", path.display())),
            ToastAction::RestoreGroups(before, picked) => {
                if picked {
                    self.view.sidebar_groups.insert(before.name().to_owned());
                }
                if let Some(file) = &self.area.file {
                    let _ = file.update(|s| before.clone().restore(s));
                }
                self.refresh(cx);
            }
            ToastAction::WaitingFor(host) => {
                self.area.overlays.push(Overlay::WaitingFor {
                    host: Some(host),
                    initial: None,
                    own: vec![],
                });
                let _ = window;
                cx.notify();
            }
        }
    }

    // ---- Changelog

    pub(super) fn open_changelog(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        self.area.overlays.push(Overlay::Changelog {
            commit: commit.or_else(prefs::started),
            all: false,
        });
        cx.notify();
    }

    fn changelog_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::Changelog { commit, all } = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let (commit, all) = (commit.clone(), *all);
        let entries = prefs::changelog(commit.as_deref());
        let subtitle = prefs::version(commit.as_deref())
            .map(|(s, m)| {
                say(
                    "changelog.version_made",
                    &[("commit", s.into()), ("made", prefs::made_when(m).into())],
                )
            })
            .unwrap_or_default();
        let shown = if all {
            entries.len()
        } else {
            entries.len().min(prefs::CHANGELOG_FIRST)
        };
        let mut rows: Vec<AnyElement> = entries[..shown]
            .iter()
            .map(|c| {
                kit::action_row(
                    c.subject.clone(),
                    Some(prefs::made_when(c.made).into()),
                    vec![],
                    vec![],
                    look,
                )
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
                    .child(say(
                        "meta.show_more",
                        &[("n", (entries.len() - shown).into())],
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Overlay::Changelog { all, .. }) = this.area.overlays.get_mut(i)
                        {
                            *all = true;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if entries.is_empty() {
            rows.push(
                kit::action_row(say("changelog.empty", &[]), None, vec![], vec![], look)
                    .into_any_element(),
            );
        }
        let body = kit::column()
            .id("changelog-body")
            .overflow_y_scroll()
            .px(px(32.))
            .py(px(24.))
            .child(kit::group(None, None, rows, look));
        self.simple_dialog(
            "changelog",
            640.,
            Some(720.),
            kit::window_title(say("changelog.title", &[]), Some(subtitle.into()), look)
                .into_any_element(),
            vec![],
            body.into_any_element(),
            look,
            cx,
        )
    }

    /// A dialog with a close button at its header's end.
    #[allow(clippy::too_many_arguments)]
    fn simple_dialog(
        &mut self,
        id: &'static str,
        w: f32,
        h: Option<f32>,
        title: AnyElement,
        end: Vec<AnyElement>,
        body: AnyElement,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut end = end;
        end.push(
            kit::round_button(SharedString::from(format!("{id}-close")), "✕")
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
        );
        kit::dialog(id, w, h, kit::header(vec![], title, end), body, look).into_any_element()
    }

    // ---- Mesh

    pub(super) fn open_mesh(&mut self, cx: &mut Context<Self>) {
        self.area.overlays.push(Overlay::Mesh);
        self.tick_area(cx);
        cx.notify();
    }

    fn mesh_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let got = self.network.read(mesh_versions::machines);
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
                            kit::text_button(
                                SharedString::from(format!("update-{}", m.id)),
                                say("update_bar.update", &[]),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.mesh_update(&m2, cx))),
                        );
                    }
                    if let Some(key) = m.key.clone() {
                        let (k1, k2) = (key.clone(), key.clone());
                        let label = m.name.clone();
                        suffix = suffix
                            .child(
                                kit::round_button(SharedString::from(format!("rename-{key}")), "✎")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let alias = this
                                            .network
                                            .read(|app| {
                                                app.hosts
                                                    .remotes
                                                    .get(&k1)
                                                    .and_then(|r| r.alias.clone())
                                            })
                                            .unwrap_or_default();
                                        let entry = this.rename_entry("", &alias, window, cx);
                                        this.area.overlays.push(Overlay::MeshRename {
                                            key: k1.clone(),
                                            entry,
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                kit::round_button(SharedString::from(format!("remove-{key}")), "🗑")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.area.overlays.push(Overlay::Alert {
                                            id: "mesh-remove",
                                            heading: say(
                                                "mesh_versions.remove_heading",
                                                &[("host", label.clone().into())],
                                            ),
                                            body: Some(say("mesh_versions.remove_body", &[])),
                                            choices: vec![
                                                Choice {
                                                    id: "cancel",
                                                    label: say("common.cancel", &[]),
                                                    kind: Response::Plain,
                                                },
                                                Choice {
                                                    id: "remove",
                                                    label: say("common.remove", &[]),
                                                    kind: Response::Destructive,
                                                },
                                            ],
                                            action: AlertAction::RemoveHost { key: k2.clone() },
                                        });
                                        cx.notify();
                                    })),
                            );
                    }
                    let rows: Vec<AnyElement> = m
                        .rows()
                        .into_iter()
                        .map(|(title, code)| self.version_row(&title, &code, &newest, look, cx))
                        .collect();
                    let mut g = kit::column()
                        .gap(px(8.))
                        .when(m.down.is_some(), |g| g.opacity(0.5));
                    g = g.child(
                        kit::row()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(m.name.clone()),
                            )
                            .child(suffix),
                    );
                    if let Some(down) = &m.down {
                        g = g.child(kit::dim(down.clone(), look));
                    }
                    if !rows.is_empty() {
                        g = g.child(kit::boxed(rows, look));
                    }
                    groups.push(g.into_any_element());
                }
            }
        }
        let end: Vec<AnyElement> = update_all
            .then(|| {
                kit::suggested("update-all", say("mesh_versions.update_all", &[]))
                    .cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                        if let Some((_, machines)) = this.network.read(mesh_versions::machines) {
                            for m in machines.iter().filter(|m| m.can_update()) {
                                this.mesh_update(m, cx);
                            }
                        }
                    }))
                    .into_any_element()
            })
            .into_iter()
            .collect();
        let body = kit::column()
            .id("mesh-body")
            .overflow_y_scroll()
            .px(px(32.))
            .py(px(24.))
            .gap(px(24.))
            .children(groups);
        self.simple_dialog(
            "mesh",
            640.,
            Some(720.),
            kit::heading(say("mesh_versions.title", &[])).into_any_element(),
            end,
            body.into_any_element(),
            look,
            cx,
        )
    }

    fn version_row(
        &mut self,
        title: &str,
        code: &mesh_versions::Code,
        newest: &mesh_versions::Newest,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (kind, said) = mesh_versions::standing(code, newest);
        let commit: AnyElement =
            match &code.commit {
                Some(c) => {
                    let c2 = c.clone();
                    div()
                        .id(SharedString::from(format!("commit-{title}-{c}")))
                        .font_family("monospace")
                        .text_color(look.accent)
                        .cursor_pointer()
                        .child(c.chars().take(7).collect::<String>())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_changelog(Some(c2.clone()), cx)
                        }))
                        .into_any_element()
                }
                None => kit::dim(say("updates.version_unknown", &[]), look).into_any_element(),
            };
        let standing = div()
            .w(px(130.))
            .text_right()
            .text_color(if kind == "newest" {
                look.dim
            } else {
                look.warning
            })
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

    fn mesh_update(&mut self, m: &mesh_versions::Machine, cx: &mut Context<Self>) {
        let Some(key) = m.ask.clone() else { return };
        let name = m.name.clone();
        let k = key.clone();
        self.call_host::<_, client_core::wire::types::Updating>(
            &key,
            mesh_versions::update_msg(),
            cx,
            move |this, reply, cx| {
                let (said, state) = mesh_versions::update_said(&reply, &name);
                this.toast_with(said, None, 6, cx);
                if let Some(state) = state {
                    this.area.overlays.push(Overlay::WaitingFor {
                        host: Some(k.clone()),
                        initial: Some(state),
                        own: vec![],
                    });
                }
            },
        );
    }

    /// A chat's row's Rename… or New Group…: a heading, the entry, Cancel and the answer (blank does nothing).
    fn row_entry_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (id, heading, ok, entry) = match &self.area.overlays[i] {
            Overlay::RowRename { bot, name, .. } => (
                "row-rename",
                say(if *bot { "sidebar.rename_bot" } else { "sidebar.rename_session" }, &[]),
                say("common.rename", &[]),
                name.clone(),
            ),
            Overlay::NewGroup { name, .. } => {
                ("row-new-group", say("new_session.new_group", &[]), say("common.create", &[]), name.clone())
            }
            Overlay::RenameGroup { name, .. } => {
                ("rename-group", say("new_session.rename_group", &[]), say("common.rename", &[]), name.clone())
            }
            Overlay::AddHost { name } => ("add-host", say("new_session.add_host", &[]), say("common.add", &[]), name.clone()),
            _ => return div().into_any_element(),
        };
        // (Add Host…'s Add only once ssh can be given what's typed: client_core::hosts::ssh_where)
        let ready = !matches!(self.area.overlays[i], Overlay::AddHost { .. })
            || client_core::hosts::ssh_where(entry.read(cx).value().trim()).is_some();
        let e = entry.clone();
        let responses = vec![
            kit::response(SharedString::from(format!("{id}-cancel")), say("common.cancel", &[]), Response::Plain)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
            kit::response(SharedString::from(format!("{id}-ok")), ok, Response::Suggested)
                .map(|el| if ready { el.cursor_pointer() } else { el.opacity(0.5) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    let typed = e.read(cx).value().to_string();
                    this.row_entry_answered(i, &typed, cx);
                }))
                .into_any_element(),
        ];
        // (Enter answers it, as a GTK entry that activates its dialog's default)
        let typed = entry.clone();
        let field = div()
            .capture_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "enter" && !ev.keystroke.modifiers.shift {
                    let text = typed.read(cx).value().to_string();
                    this.row_entry_answered(i, &text, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Input::new(&entry))
            .into_any_element();
        kit::alert(id, heading, None, Some(field), responses, 400., look).into_any_element()
    }

    /// Rename…'s or New Group…'s answer, the dialog closed.
    pub(super) fn row_entry_answered(&mut self, i: usize, typed: &str, cx: &mut Context<Self>) {
        if i >= self.area.overlays.len() {
            return;
        }
        // (Add Host… stays open till what's typed is somewhere ssh can go)
        if matches!(self.area.overlays[i], Overlay::AddHost { .. }) && client_core::hosts::ssh_where(typed.trim()).is_none() {
            return;
        }
        match self.area.overlays.remove(i) {
            Overlay::AddHost { .. } => self.add_host(typed.trim(), cx),
            Overlay::RowRename { item, bot, .. } => self.rename_row(item, bot, typed, cx),
            Overlay::NewGroup { chat, .. } => self.new_group(chat, typed),
            Overlay::RenameGroup { old, .. } => self.rename_group(&old, typed, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Add Host…: another machine's host by where ssh goes, which runs Baude's host there; kept from then on, reached or
    /// not (windowremote.ask_add_host).
    pub(super) fn ask_add_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = cx.new(|cx| gpui_kit::input::InputState::new(window, cx).placeholder(say("new_session.host_placeholder", &[])));
        cx.subscribe(&entry, |_, _, _: &gpui_kit::input::InputEvent, cx| cx.notify()).detach();
        entry.update(cx, |s, cx| s.focus(window, cx));
        self.menu = None;
        self.area.overlays.push(Overlay::AddHost { name: entry });
        cx.notify();
    }

    fn add_host(&mut self, dest: &str, cx: &mut Context<Self>) {
        let Some(address) = client_core::hosts::ssh_where(dest) else { return };
        // (its connection started as it's kept: inside the runtime)
        let _inside = self.runtime.enter();
        self.network.add(address, true);
        self.toast(say("hosts.looking_for_baude", &[("dest", dest.into())]), cx);
    }

    fn mesh_rename_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::MeshRename { key, entry } = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let (key, entry) = (key.clone(), entry.clone());
        let (label, own) = self.network.read(|app| {
            let r = app.hosts.remotes.get(&key);
            (
                r.and_then(|r| r.label().map(str::to_owned))
                    .unwrap_or_else(|| key.clone()),
                r.and_then(|r| r.info.as_ref().and_then(|i| i.name.clone()))
                    .unwrap_or_default(),
            )
        });
        let (k, e, entry_field) = (key.clone(), entry.clone(), entry.clone());
        let responses = vec![
            kit::response("rename-cancel", say("common.cancel", &[]), Response::Plain)
                .cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
            kit::response("rename-ok", say("common.rename", &[]), Response::Suggested)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let text = e.read(cx).value().to_string();
                    this.network.rename(&k, &text);
                    this.close_overlay(cx);
                }))
                .into_any_element(),
        ];
        kit::alert(
            "mesh-rename",
            say("mesh_versions.rename_heading", &[("host", label.into())]),
            Some(say("mesh_versions.rename_body", &[("name", own.into())]).into()),
            // (Enter renames, as a GTK entry activating its dialog's default: BaudeInternal#692)
            Some(
                div()
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, _, cx| {
                        let text = entry.read(cx).value().to_string();
                        this.network.rename(&key, &text);
                        this.close_overlay(cx);
                        cx.stop_propagation();
                    }))
                    .child(Input::new(&entry_field))
                    .into_any_element(),
            ),
            responses,
            400.,
            look,
        )
        .into_any_element()
    }

    // ---- Waiting For

    fn waiting_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::WaitingFor { host, initial, own } = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let (host, initial, own) = (host.clone(), initial.clone(), own.clone());
        let hostkey = host.clone().unwrap_or_default();
        let state = host
            .as_ref()
            .and_then(|h| {
                self.network.read(|app| {
                    app.hosts
                        .remotes
                        .get(h)
                        .and_then(|r| r.info.as_ref())
                        .and_then(|i| i.restart.clone().flatten())
                })
            })
            .or(initial);
        let chat = |id: &str| {
            self.network.read(|app| {
                let s = app
                    .hosts
                    .remotes
                    .get(&hostkey)?
                    .chats
                    .iter()
                    .find(|c| c.id == id)?;
                let name = s
                    .bot
                    .as_ref()
                    .and_then(Option::as_ref)
                    .map(|b| b.name.clone())
                    .unwrap_or_default();
                let bot = s
                    .bot
                    .as_ref()
                    .and_then(Option::as_ref)
                    .map(|_| (hostkey.clone(), id.to_owned(), name.clone()));
                Some((name, bot))
            })
        };
        let rows = restart::blockers(state.as_ref(), &own, &hostkey, chat);
        let list: AnyElement = if rows.is_empty() {
            kit::boxed(
                vec![
                    div()
                        .py(px(12.))
                        .flex()
                        .justify_center()
                        .text_color(look.dim)
                        .child(say("hosts.restart_nothing", &[]))
                        .into_any_element(),
                ],
                look,
            )
            .into_any_element()
        } else {
            let els: Vec<AnyElement> = rows
                .into_iter()
                .map(|b| {
                    let prefix = match &b.bot {
                        Some((_, _, name)) => kit::avatar(name, 20.),
                        None => kit::icon(kit::icon_path(b.icon), 16.)
                            .text_color(if b.waiting { look.warning } else { look.fg })
                            .into_any_element(),
                    };
                    let see = b.session.clone().map(|s| {
                        let h = hostkey.clone();
                        kit::text_button(
                            SharedString::from(format!("see-{s}")),
                            say("hosts.see_thread", &[]),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.area.overlays.clear();
                            this.open_chat(
                                client_core::state::HostItem {
                                    host: h.clone(),
                                    id: s.clone(),
                                },
                                window,
                                cx,
                            );
                        }))
                        .into_any_element()
                    });
                    kit::action_row(b.title, None, vec![prefix], see.into_iter().collect(), look)
                        .into_any_element()
                })
                .collect();
            kit::boxed(els, look).into_any_element()
        };
        let h2 = host.clone();
        let respond = move |now: Option<bool>| {
            let h = h2.clone();
            move |this: &mut Shell,
                  _: &gpui::ClickEvent,
                  _: &mut Window,
                  cx: &mut Context<Shell>| {
                this.close_overlay(cx);
                let msg = match now {
                    Some(now) => Some(restart::restart_msg(now)),
                    None => h.as_ref().map(|_| restart::free_msg()),
                };
                if let (Some(msg), Some(h)) = (msg, h.clone()) {
                    let client = this.client_for(&h);
                    let _ = this
                        .runtime
                        .spawn(async move { restart::send_restart(client, &msg).await });
                }
            }
        };
        let responses = vec![
            kit::response(
                "wait-force",
                say("hosts.force_restart", &[]),
                Response::Destructive,
            )
            .cursor_pointer().on_click(cx.listener(respond(Some(true))))
            .into_any_element(),
            kit::response(
                "wait-restart",
                say("shared_settings.restart", &[]),
                Response::Suggested,
            )
            .on_click(cx.listener(respond(Some(false))))
            .into_any_element(),
        ];
        let extra = kit::column().gap(px(8.)).child(
            div()
                .id("wait-list")
                .max_h(px(320.))
                .overflow_y_scroll()
                .child(list),
        );
        kit::alert(
            "waiting-for",
            say("hosts.restart_blockers", &[]),
            None,
            Some(extra.into_any_element()),
            responses,
            600.,
            look,
        )
        .into_any_element()
    }

    // ---- restarts, quit, copy, record, read-only

    /// ☰ → Restart Baude: this process replaced by a fresh one that puts the window back, drafts too.
    pub(super) fn restart_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restart_onto(None, window, cx);
    }

    /// What this window keeps across a restart: its folder, chat, size and side panel, and its drafts (the box's
    /// first: the open chat's own isn't in drafts till it's left).
    fn restart_part(&self, size: Option<(i32, i32)>, cx: &gpui::App) -> (restart::WindowState, Vec<(Option<client_core::state::HostItem>, String)>) {
        let typed = self.composer.read(cx).value().to_string();
        let mut drafts: Vec<_> = (!typed.trim().is_empty())
            .then(|| (self.view.selected_chat.clone(), typed))
            .into_iter()
            .collect();
        let open = self.view.selected_chat.clone();
        let typed_kept = !drafts.is_empty();
        drafts.extend(
            self.drafts
                .iter()
                .filter(|(k, _)| Some(*k) != open.as_ref() || !typed_kept)
                .map(|(k, v)| (Some(k.clone()), v.to_string())),
        );
        // (its chat wells: the window's own its session, the others split in beside it again, the active one active)
        let wells = self
            .wells_in(None)
            .into_iter()
            .map(|id| {
                let (of, side) = self.well_place(id);
                client_core::wells::WellState { id, session: self.well_chat(id).map(|c| c.id), of, side }
            })
            .collect();
        let window = restart::WindowState {
            cwd: self.cwd.clone().unwrap_or_default(),
            session: self.well_chat(super::wells::MAIN).map(|c| c.id),
            size,
            panel: self.view.side_panel_open,
            wells,
            active: if self.active_frame.is_none() { self.active_well() } else { super::wells::MAIN },
        };
        (window, drafts)
    }

    /// Restarted, onto program if given (an update's, app_update.rs), else this one: every window put back (this one
    /// first, from the arguments; the rest as the app starts: restart::others), each with its chat, size and panel,
    /// and every draft, as ☰ → Restart Baude does.
    pub(super) fn restart_onto(&mut self, program: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        // (the open chat's box kept by its host now, not left to its debounce, which the restart would cut short)
        self.leave_draft(cx);
        let size_of = |b: gpui::Bounds<gpui::Pixels>| Some((f32::from(b.size.width) as i32, f32::from(b.size.height) as i32));
        let (first, mut drafts) = self.restart_part(size_of(window.bounds()), cx);
        let mut windows = vec![first];
        let me = cx.entity_id();
        for other in super::meta_page::windows().into_iter().filter_map(|w| w.upgrade()).filter(|s| s.entity_id() != me) {
            // (its box kept by its host now too, as this one's)
            other.update(cx, |s, cx| s.leave_draft(cx));
            let handle = other.read(cx).window;
            let size = handle.update(cx, |_, w, _| size_of(w.bounds())).ok().flatten();
            let (state, theirs) = other.read(cx).restart_part(size, cx);
            windows.push(state);
            // (a chat's draft once: the first window's, if two have it)
            for (k, v) in theirs {
                if !drafts.iter().any(|(d, _)| *d == k) {
                    drafts.push((k, v));
                }
            }
        }
        let window = windows[0].clone();
        let state = restart::RestartState { windows, drafts };
        if let Err(e) = restart::keep(&state) {
            self.toast(e.to_string(), cx);
            return;
        }
        let args = restart::window_args(&window);
        let error = match &program {
            Some(program) => restart::exec_at(program, &args),
            None => restart::exec_self(&args),
        };
        self.toast(error.to_string(), cx);
    }

    /// A restart's drafts put back.
    pub(super) fn restored_drafts(&mut self) {
        if let Some(state) = restored() {
            for (k, v) in restart::drafts(&state) {
                if let Some(k) = k {
                    self.drafts.insert(k, v.into());
                }
            }
        }
    }

    /// ☰ → Restart Daemon.
    pub(super) fn restart_daemon(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        }) else {
            self.toast(say("hosts.daemon_restarted", &[]), cx);
            return;
        };
        let k = key.clone();
        let client = self.client_for(&key);
        let task = self
            .runtime
            .spawn(async move { restart::send_restart(client, &restart::restart_msg(false)).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                match reply {
                    Ok(Ok(_)) => {}
                    Ok(Err(err)) if err.code == Some(restart::UNSUPPORTED) => {
                        let client = this.client_for(&k);
                        let older = this.runtime.spawn(async move {
                            restart::send_quit(client, &restart::older_msg(false)).await
                        });
                        cx.spawn(async move |weak, cx| {
                            if let Ok(Ok(restart::QuitReply::Busy(busy))) = older.await {
                                let n = busy.sessions.as_ref().map_or(1, |s| s.len().max(1));
                                let _ = weak.update(cx, |this, cx| {
                                    this.toast(
                                        say("hosts.restart_waiting", &[("n", n.into())]),
                                        cx,
                                    );
                                });
                            }
                        })
                        .detach();
                        return;
                    }
                    Ok(Err(err)) => {
                        this.toast(
                            say("hosts.restart_failed", &[("why", err.error.into())]),
                            cx,
                        );
                        return;
                    }
                    Err(why) => {
                        this.toast(say("hosts.restart_failed", &[("why", why.into())]), cx);
                        return;
                    }
                }
                let state = this.network.read(|app| {
                    app.hosts
                        .remotes
                        .get(&k)
                        .and_then(|r| r.info.as_ref())
                        .and_then(|i| i.restart.clone().flatten())
                });
                if let Some(said) = state.as_ref().and_then(|s| restart::said(s, None)) {
                    this.toast_with(
                        said,
                        Some((
                            say("hosts.restart_details", &[]),
                            ToastAction::WaitingFor(k.clone()),
                        )),
                        10,
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// ☰ → Quit Baude: the daemon (asked first when something runs), every Emission, then Baude.
    pub(super) fn quit_all(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        let Some(key) = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        }) else {
            restart::quit_emissions();
            cx.quit();
            return;
        };
        let client = self.client_for(&key);
        let task = self.runtime.spawn(async move {
            restart::send_quit(client, &restart::quit_msg(confirmed)).await
        });
        cx.spawn(async move |weak, cx| {
            let reply = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                match reply {
                    Ok(restart::QuitReply::Quitting(_)) => {
                        restart::quit_emissions();
                        cx.quit();
                    }
                    Ok(restart::QuitReply::Busy(busy)) if !confirmed => {
                        let why = restart::quit_blockers(&busy, &host_filter::this_machine());
                        this.area.overlays.push(Overlay::Alert {
                            id: "quit",
                            heading: say("code_apart.quit_heading", &[("app", "Baude".into())]),
                            body: Some(format!(
                                "{}\n{}",
                                say("code_apart.quit_body", &[("app", "Baude".into())]),
                                why.iter()
                                    .map(|w| format!("• {w}"))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            )),
                            choices: vec![
                                Choice {
                                    id: "cancel",
                                    label: say("common.cancel", &[]),
                                    kind: Response::Plain,
                                },
                                Choice {
                                    id: "quit",
                                    label: say("code_apart.quit", &[]),
                                    kind: Response::Destructive,
                                },
                            ],
                            action: AlertAction::Quit,
                        });
                    }
                    Ok(restart::QuitReply::Busy(_)) => {
                        this.toast(
                            say("code_apart.quit_failed", &[("why", "busy".into())]),
                            cx,
                        );
                    }
                    Ok(restart::QuitReply::Error(err)) => {
                        this.toast(
                            say("code_apart.quit_failed", &[("why", err.error.into())]),
                            cx,
                        );
                    }
                    Err(why) => {
                        this.toast(
                            say("code_apart.quit_failed", &[("why", why.into())]),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// ☰ → Copy Transcript for an Issue.
    pub(super) fn copy_transcript(&mut self, cx: &mut Context<Self>) {
        let text = self
            .report(transcript_report::REPORT_MOST)
            .unwrap_or_else(|| say("report.nothing_said", &[]) + "\n");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.toast(say("window.transcript_copied", &[]), cx);
    }

    pub(super) fn report(&self, most: usize) -> Option<String> {
        let item = self.view.selected_chat.clone()?;
        let (entries, session, host) = self.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host)?;
            let entries = remote
                .transcripts
                .get(&item.id)
                .map(transcript_report::entries)?;
            let session = remote.chats.iter().find(|c| c.id == item.id).cloned();
            let host = if remote.mine() {
                host_filter::this_machine()
            } else {
                remote.label().unwrap_or(&remote.key).to_owned()
            };
            Some((entries, session, host))
        })?;
        if entries.is_empty() {
            return None;
        }
        let model = session
            .as_ref()
            .and_then(|s| s.model.as_ref().and_then(Option::as_deref))
            .unwrap_or("default");
        let effort = session
            .as_ref()
            .and_then(|s| s.effort.as_ref().and_then(Option::as_deref));
        let mode = session
            .as_ref()
            .and_then(|s| s.mode.as_ref().and_then(Option::as_deref))
            .unwrap_or_default();
        let account = session
            .as_ref()
            .and_then(|s| s.account.as_ref().and_then(Option::as_ref))
            .map(|a| a.name.as_str());
        let cwd = session
            .as_ref()
            .and_then(|s| s.cwd.as_ref().and_then(Option::as_deref))
            .unwrap_or_default();
        let head = transcript_report::head(
            Some(&item.id),
            model,
            None,
            effort,
            mode,
            &host,
            account,
            cwd,
            "",
            None,
            &[],
        );
        Some(transcript_report::report(&head, entries, most))
    }

    /// ☰ → Open in Record: the Record running here handed this chat, else started on it (one gone as it started said).
    pub(super) fn open_record(&mut self, cx: &mut Context<Self>) {
        let chat = self.view.selected_chat.clone().and_then(|item| {
            self.network.read(|app| {
                let r = app.hosts.remotes.get(&item.host)?;
                r.mine().then_some(())?;
                r.chats
                    .iter()
                    .find(|c| c.id == item.id)?
                    .transcript
                    .clone()
                    .flatten()
            })
        });
        let chat = chat.filter(|p| std::path::Path::new(p).exists());
        launch_record(
            self,
            client_core::record_launch::Open::chat(chat.as_deref()),
            cx,
            |this, said, cx| this.toast(said, cx),
        );
    }

    /// Whether the open chat is read-only: chosen, or archived (☰'s item checked and greyed).
    pub(super) fn read_only(&self) -> (bool, bool) {
        let Some(item) = self.view.selected_chat.clone() else {
            return (false, false);
        };
        let archived = self.network.read(|app| {
            app.hosts
                .remotes
                .get(&item.host)
                .and_then(|r| r.chats.iter().find(|c| c.id == item.id))
                .is_some_and(|s| s.archived == Some(true))
        });
        (
            client_core::main_menu::read_only(&self.area.settings, &item.id) || archived,
            archived,
        )
    }

    pub(super) fn toggle_read_only(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.view.selected_chat.clone() else {
            return;
        };
        let (on, archived) = self.read_only();
        if archived {
            return;
        }
        let kept = client_core::main_menu::read_only_kept(&self.area.settings, &item.id, !on);
        self.save_setting(|s| s.read_only_sessions = kept);
        cx.notify();
    }

    // ---- Bot Settings and a chat's Access

    pub(super) fn open_bot_settings(
        &mut self,
        host: &str,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listed = self.network.read(|app| {
            app.hosts
                .remotes
                .get(host)
                .and_then(|r| r.chats.iter().find(|c| c.id == session))
                .cloned()
        });
        let bot = listed.as_ref().and_then(|s| s.bot.clone().flatten());
        let title = listed
            .as_ref()
            .and_then(|s| s.title.as_ref().and_then(Option::as_deref))
            .unwrap_or_default();
        let name = bot_settings::first_name(bot.as_ref(), title);
        let entry = self.input(&say("common.name", &[]), &name, window, cx);
        // (the name focused as it opens, as Python's entry.grab_focus())
        entry.update(cx, |s, cx| s.focus(window, cx));
        let has_picture = bot
            .as_ref()
            .is_some_and(|b| b.picture.as_ref().and_then(Option::as_ref).is_some());
        self.area.overlays.push(Overlay::BotSettings {
            host: host.to_owned(),
            session: session.to_owned(),
            name: entry,
            picture: None,
            picked: None,
            is_bot: bot.is_some(),
        });
        if has_picture {
            self.call_host::<_, client_core::wire::types::BotPictureReply>(
                host,
                bot_settings::picture_msg(session),
                cx,
                |this, reply, _| {
                    if let (Ok(reply), Some(Overlay::BotSettings { picture, .. })) =
                        (reply, this.area.overlays.last_mut())
                    {
                        *picture = bot_settings::picture_of(&reply);
                    }
                },
            );
        }
        cx.notify();
    }

    fn bot_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::BotSettings {
            host,
            session,
            name,
            picture,
            picked,
            is_bot,
        } = &self.area.overlays[i]
        else {
            return div().into_any_element();
        };
        let (host, session, name, is_bot) = (host.clone(), session.clone(), name.clone(), *is_bot);
        let shown = picked.clone().filter(|p| !p.is_empty()).or_else(|| {
            if picked.is_some() {
                None
            } else {
                picture.clone()
            }
        });
        let typed = bot_settings::name_of(&name.read(cx).value());
        let face: AnyElement = match shown.clone() {
            Some(png) => img(Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                png,
            )))
            .size(px(64.))
            .rounded_full()
            .into_any_element(),
            None => kit::avatar(
                &if typed.is_empty() {
                    say("sidebar.bot", &[])
                } else {
                    typed.clone()
                },
                64.,
            )
            .into_any_element(),
        };
        let choose = kit::text_button("bot-choose", say("bot_settings.choose_picture", &[]))
            .tab_index(4)
            .on_click(cx.listener(move |_, _, _, cx| {
                let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: None,
                });
                cx.spawn(async move |weak, cx| {
                    if let Ok(Ok(Some(paths))) = paths.await
                        && let Some(path) = paths.first()
                    {
                        let got = bot_settings::picture_file(path);
                        let _ = weak.update(cx, |this, cx| match got {
                            Ok(png) => {
                                if let Some(Overlay::BotSettings { picked, .. }) =
                                    this.area.overlays.get_mut(i)
                                {
                                    *picked = Some(png);
                                }
                                cx.notify();
                            }
                            Err(why) => this.toast(why, cx),
                        });
                    }
                })
                .detach();
            }));
        let had = picture.is_some();
        let remove = shown.is_some().then(|| {
            kit::text_button("bot-remove", say("bot_settings.remove_picture", &[]))
                .tab_index(5)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(Overlay::BotSettings { picked, .. }) = this.area.overlays.get_mut(i)
                    {
                        *picked = had.then(Vec::new);
                    }
                    cx.notify();
                }))
        });
        let extra = kit::column()
            .gap(px(12.))
            .items_center()
            .child(face)
            .child(kit::row().gap(px(6.)).child(choose).children(remove))
            .child(div().w_full().child(Input::new(&name).tab_index(1)));
        let (heading, body, save_label) = bot_settings::words(is_bot);
        let responses = vec![
            kit::response("bot-cancel", say("common.cancel", &[]), Response::Plain)
                .tab_index(2)
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
            kit::response("bot-save", save_label, Response::Suggested)
                .tab_index(3)
                .disabled(typed.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(Overlay::BotSettings { picked, .. }) = this.area.overlays.get(i)
                    else {
                        return;
                    };
                    let msg = bot_settings::bot_msg(&session, &typed, picked.as_deref());
                    this.close_overlay(cx);
                    this.call_host::<_, client_core::wire::types::BotSetReply>(
                        &host,
                        msg,
                        cx,
                        |this, reply, cx| {
                            if let Err(why) = reply {
                                this.toast(bot_settings::failed(&why), cx);
                            }
                        },
                    );
                }))
                .into_any_element(),
        ];
        kit::alert(
            "bot-settings",
            heading,
            body.map(Into::into),
            Some(extra.into_any_element()),
            responses,
            400.,
            look,
        )
        .into_any_element()
    }

    pub(super) fn open_chat_access(
        &mut self,
        host: &str,
        session: &str,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.area.access_text.is_none() {
            self.area.access_text = Some(self.input("", "", window, cx));
        }
        self.area.overlays.push(Overlay::ChatAccess {
            host: host.to_owned(),
            session: session.to_owned(),
            title: title.to_owned(),
            state: None,
        });
        self.call_host::<_, client_core::wire::types::AccessReply>(
            host,
            ar::chat_msg(session),
            cx,
            |this, reply, cx| {
                this.chat_access_took(reply.map(|r| ar::state_from_access(&r)), cx)
            },
        );
        cx.notify();
    }

    fn chat_access_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::ChatAccess {
            host, title, state, ..
        } = &self.area.overlays[i]
        else {
            return div().into_any_element();
        };
        let (host_key, title, state) = (host.clone(), title.clone(), state.clone());
        let host = host_filter::HostChoice {
            key: host_key.clone(),
            remote: host_key.clone(),
            name: String::new(),
            alive: true,
        };
        let mut lines = kit::column().gap(px(4.)).child(
            div()
                .font_weight(gpui::FontWeight::BOLD)
                .child(ar::named("manage")),
        );
        if let Some(state) = &state {
            for rule in ar::rules_of("manage") {
                let keys = state.keys(&rule, true);
                let field = self.access_field(&host, &rule, &keys, state, true, look, cx);
                lines = lines.child(
                    kit::row()
                        .gap(px(8.))
                        .child(div().w(px(48.)).text_color(look.dim).child(ar::side(&rule)))
                        .child(field),
                );
            }
        }
        let responses = vec![
            kit::response(
                "chat-access-close",
                say("common.close", &[]),
                Response::Plain,
            )
            .cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                this.area.access_typing = None;
                this.close_overlay(cx);
            }))
            .into_any_element(),
        ];
        kit::alert(
            "chat-access",
            say("access.chat_access", &[]),
            Some(title.into()),
            Some(
                kit::boxed(vec![lines.px(px(12.)).py(px(8.)).into_any_element()], look)
                    .into_any_element(),
            ),
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    // ---- Add Subscription, the account forms and their sign-in

    fn add_kind_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::AddKind { host } = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let at = *host;
        let hosts = self.hosts_here();
        let picked = hosts.get(at).cloned();
        let section = picked.as_ref().map(|h| {
            self.area
                .subs
                .iter()
                .find(|s| s.host.as_ref() == Some(h))
                .cloned()
                .unwrap_or_else(|| subs::HostSubs::new(h.clone()))
        });
        let host_name = picked.as_ref().map(|h| h.name.clone()).unwrap_or_default();
        let open = self.area.drop.as_deref() == Some("add-host");
        let face = kit::drop_face("add-host-face", host_name, None, look).cursor_pointer().on_click(cx.listener(
            |this, _, _, cx| {
                this.area.drop = if this.area.drop.as_deref() == Some("add-host") {
                    None
                } else {
                    Some("add-host".to_owned())
                };
                cx.notify();
            },
        ));
        let list = open.then(|| {
            let rows = hosts
                .iter()
                .enumerate()
                .map(|(n, h)| {
                    kit::option_row(
                        SharedString::from(format!("add-host-{n}")),
                        h.name.clone(),
                        None,
                        n == at,
                        look,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Overlay::AddKind { host }) = this.area.overlays.get_mut(i) {
                            *host = n;
                        }
                        this.area.drop = None;
                        cx.notify();
                    }))
                    .into_any_element()
                })
                .collect();
            gpui::deferred(gpui::anchored().child(kit::drop_list(rows, look, 220.)))
                .with_priority(3)
        });
        let mut rows = vec![
            kit::action_row(
                say("new_session.host", &[]),
                None,
                vec![],
                vec![
                    div()
                        .relative()
                        .child(face)
                        .children(list)
                        .into_any_element(),
                ],
                look,
            )
            .into_any_element(),
        ];
        if let Some(section) = section {
            for (provider, title, logo, missing) in subs::kinds(&section) {
                let off = missing.is_some();
                let h = picked.clone();
                let p = provider.clone();
                let row = kit::action_row(
                    title,
                    missing.map(Into::into),
                    vec![
                        kit::icon(kit::icon_path(&format!("baude-model-{logo}-symbolic")), 16.)
                            .text_color(look.fg)
                            .into_any_element(),
                    ],
                    if off {
                        vec![]
                    } else {
                        vec![
                            kit::icon("adwaita/go-next-symbolic.svg", 16.)
                                .text_color(look.fg)
                                .into_any_element(),
                        ]
                    },
                    look,
                )
                .id(SharedString::from(format!("kind-{provider}")))
                .when(!off, |r| {
                    r.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.area.overlays.pop();
                            if let Some(h) = h.clone() {
                                this.account_form(&h, FormKind::Add, &p, None, window, cx);
                            }
                        }))
                });
                rows.push(row.when(off, |r| r.opacity(0.5)).into_any_element());
            }
        }
        // (OpenRouter, BaudeInternal#655: an OpenAI-compatible endpoint added with its key, its models pi's)
        if let Some(h) = picked.clone() {
            let (takes, on) = self.openrouter_state(&h);
            if takes {
                let sub = if on {
                    say("subscriptions.openrouter_added", &[("host", h.name.clone().into())])
                } else {
                    say("subscriptions.openrouter_tip", &[])
                };
                let row = kit::action_row(
                    say("subscriptions.openrouter", &[]),
                    Some(sub.into()),
                    vec![
                        kit::icon("adwaita/web-browser-symbolic.svg", 16.)
                            .text_color(look.fg)
                            .into_any_element(),
                    ],
                    vec![
                        kit::icon("adwaita/go-next-symbolic.svg", 16.)
                            .text_color(look.fg)
                            .into_any_element(),
                    ],
                    look,
                )
                .id("kind-openrouter")
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.area.overlays.pop();
                    this.openrouter_form(&h, on, window, cx);
                }));
                rows.push(row.into_any_element());
            }
        }
        let responses = vec![
            kit::response("add-cancel", say("common.cancel", &[]), Response::Plain)
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
        ];
        kit::alert(
            "add-kind",
            say("subscriptions.add_heading", &[]),
            None,
            Some(kit::boxed(rows, look).into_any_element()),
            responses,
            400.,
            look,
        )
        .into_any_element()
    }

    /// Whether host supports endpoint_add and whether OpenRouter is already added there.
    fn openrouter_state(&self, host: &host_filter::HostChoice) -> (bool, bool) {
        self.network
            .read(|s| {
                s.hosts
                    .remotes
                    .get(&host.remote)
                    .and_then(|r| r.info.as_ref())
                    .map(|info| (subs::takes_openrouter(info), subs::openrouter_on(info)))
            })
            .unwrap_or((true, false))
    }

    /// Add OpenRouter (or replace/remove its key) on a host (BaudeInternal#655).
    fn openrouter_form(
        &mut self,
        host: &host_filter::HostChoice,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = say("subscriptions.openrouter_key_hint", &[]);
        let key = cx.new(|cx| {
            gpui_kit::input::InputState::new(window, cx)
                .placeholder(placeholder)
                .masked(true)
        });
        let _change = cx.subscribe(&key, |_, _, ev, cx| {
            if matches!(ev, gpui_kit::input::InputEvent::Change) {
                cx.notify();
            }
        });
        key.update(cx, |s, cx| s.focus(window, cx));
        self.area.overlays.push(Overlay::OpenRouter(super::area::OpenRouterForm {
            host: host.clone(),
            key,
            _change,
            on,
            status: None,
            busy: false,
        }));
        cx.notify();
    }

    fn openrouter_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::OpenRouter(form) = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let heading = say(
            "subscriptions.openrouter_heading",
            &[("host", form.host.name.clone().into())],
        );
        let button = if form.on {
            say("subscriptions.openrouter_replace", &[])
        } else {
            say("subscriptions.openrouter_add", &[])
        };
        let key_empty = form.key.read(cx).value().trim().is_empty();
        let (on, busy, status, key_input) = (form.on, form.busy, form.status.clone(), form.key.clone());
        let mut extra = kit::column().gap(px(8.)).w(px(360.)).child(
            div()
                .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, _, cx| {
                    this.openrouter_submit(i, cx);
                    cx.stop_propagation();
                }))
                .child(Input::new(&key_input).mask_toggle().tab_index(1)),
        );
        if let Some(status) = status {
            extra = extra.child(div().text_color(look.warning).child(status));
        }
        if on {
            extra = extra.child(
                gpui_kit::button::ButtonVariants::danger(kit::text_button(
                    "openrouter-remove",
                    say("subscriptions.openrouter_remove", &[]),
                ))
                .tab_index(3)
                .disabled(busy)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.openrouter_send(i, None, cx))),
            );
        }
        // (Add OpenRouter at the dialog's foot beside Close, the size of every dialog's answers)
        let responses = vec![
            kit::response("openrouter-close", say("common.close", &[]), Response::Plain)
                .tab_index(4)
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
            kit::response("openrouter-submit", button, Response::Suggested)
                .tab_index(2)
                .disabled(busy || key_empty)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.openrouter_submit(i, cx)))
                .into_any_element(),
        ];
        kit::alert(
            "openrouter-form",
            heading,
            None,
            Some(extra.into_any_element()),
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    fn openrouter_submit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Overlay::OpenRouter(form)) = self.area.overlays.get(i) else {
            return;
        };
        if form.busy {
            return;
        }
        let key = form.key.read(cx).value().trim().to_owned();
        if key.is_empty() {
            return;
        }
        self.openrouter_send(i, Some(key), cx);
    }

    fn openrouter_send(&mut self, i: usize, key: Option<String>, cx: &mut Context<Self>) {
        let remote = match self.area.overlays.get_mut(i) {
            Some(Overlay::OpenRouter(f)) if !f.busy => {
                f.busy = true;
                f.status = None;
                f.host.remote.clone()
            }
            _ => return,
        };
        let finish = |this: &mut Self, reply: Result<client_core::wire::types::EndpointsReply, String>, _: &mut Context<Self>| match reply {
            Ok(_) => {
                if matches!(this.area.overlays.last(), Some(Overlay::OpenRouter(_))) {
                    this.area.overlays.pop();
                }
            }
            Err(e) => {
                if let Some(Overlay::OpenRouter(f)) = this.area.overlays.last_mut() {
                    f.busy = false;
                    f.status = Some(e);
                }
            }
        };
        match key {
            Some(k) => self.call_host::<_, client_core::wire::types::EndpointsReply>(
                &remote,
                subs::openrouter_add(&k),
                cx,
                finish,
            ),
            None => self.call_host::<_, client_core::wire::types::EndpointsReply>(
                &remote,
                subs::openrouter_remove(),
                cx,
                finish,
            ),
        }
    }

    /// An Add account, Rename, Replace Token or Sign In Again form (Sign In Again starts at once).
    pub(super) fn account_form(
        &mut self,
        host: &host_filter::HostChoice,
        kind: FormKind,
        provider: &str,
        account: Option<client_core::wire::types::Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let claude_cli = self
            .area
            .subs
            .iter()
            .find(|s| s.host.as_ref() == Some(host))
            .is_none_or(|s| s.claude_cli);
        let words = subs::add_words(provider, claude_cli);
        let name_text = account
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let name = self.input(
            &say("subscriptions.name_hint", &[]),
            if kind == FormKind::Rename {
                &name_text
            } else {
                ""
            },
            window,
            cx,
        );
        let hint = match kind {
            FormKind::Token => say("subscriptions.token_hint", &[]),
            _ => words.token_hint.clone(),
        };
        let text = self.input(&hint, "", window, cx);
        let code = self.input(&say("sign_in.code_hint", &[]), "", window, cx);
        // (the first box focused as it opens: the name, or the token where there's no name)
        match kind {
            FormKind::Add => name.update(cx, |s, cx| s.focus(window, cx)),
            // (its name all selected, so typing replaces it: BaudeInternal#692)
            FormKind::Rename => name.update(cx, |s, cx| {
                s.select_all_text(cx);
                s.focus(window, cx);
            }),
            FormKind::Token => text.update(cx, |s, cx| s.focus(window, cx)),
            FormKind::SignInAgain => {}
        }
        self.area.overlays.push(Overlay::AccountForm(AccountForm {
            host: host.clone(),
            kind,
            provider: provider.to_owned(),
            source: if kind == FormKind::Token {
                Source::Token
            } else {
                words.sources[0]
            },
            name,
            text,
            status: None,
            busy: false,
            card: None,
            sign_in: None,
            code,
            account: account.clone(),
        }));
        if kind == FormKind::SignInAgain
            && let Some(account) = account
        {
            self.start_sign_in(subs::sign_in_again_msg(&account), cx);
        }
        cx.notify();
    }

    fn form_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::AccountForm(form) = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let claude_cli = self
            .area
            .subs
            .iter()
            .find(|s| s.host.as_ref() == Some(&form.host))
            .is_none_or(|s| s.claude_cli);
        let words = subs::add_words(&form.provider, claude_cli);
        let account_name = form
            .account
            .as_ref()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let (heading, button) = match form.kind {
            FormKind::Add => (words.heading.clone(), words.button(form.source).to_owned()),
            FormKind::Rename => (
                say(
                    "subscriptions.rename_heading",
                    &[("name", account_name.clone().into())],
                ),
                say("common.rename", &[]),
            ),
            FormKind::Token => (
                say(
                    "subscriptions.replace_heading",
                    &[("name", account_name.clone().into())],
                ),
                say("common.save", &[]),
            ),
            FormKind::SignInAgain => (
                say(
                    "subscriptions.sign_in_heading",
                    &[("name", account_name.clone().into())],
                ),
                say("sign_in.sign_in", &[]),
            ),
        };
        let mut extra = kit::column().gap(px(8.)).w(px(360.));
        if form.kind == FormKind::Rename {
            // (Enter renames, as a GTK entry activating its dialog's default: BaudeInternal#692)
            extra = extra.child(
                div()
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, _, cx| {
                        this.form_submit(i, cx);
                        cx.stop_propagation();
                    }))
                    .child(Input::new(&form.name).tab_index(1)),
            );
        } else if form.kind == FormKind::Add {
            extra = extra.child(Input::new(&form.name).tab_index(1));
        }
        if form.kind == FormKind::Add && words.sources.len() > 1 {
            let mut tabs = kit::row().gap(px(1.));
            for s in words.sources.clone() {
                let on = s == form.source;
                tabs = tabs.child(
                    div()
                        .id(SharedString::from(format!("src-{s:?}")))
                        .flex_1()
                        .flex()
                        .justify_center()
                        .py(px(5.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .bg(if on {
                            look.fg.opacity(0.15)
                        } else {
                            look.fg.opacity(0.07)
                        })
                        .tab_index(4)
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .focus(|st| st.border_color(look.ring))
                        .child(AddWords::tab(s))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_source(i, s, cx)))
                        .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                this.pick_source(i, s, cx);
                                cx.stop_propagation();
                            }
                        })),
                );
            }
            extra = extra.child(tabs);
        }
        if (form.kind == FormKind::Add && form.source != Source::Login)
            || form.kind == FormKind::Token
        {
            extra = extra.child(Input::new(&form.text).tab_index(2));
        }
        let (card, code, status, busy) = (
            form.card.clone(),
            form.code.clone(),
            form.status.clone(),
            form.busy,
        );
        if let Some(card) = &card {
            // (the sign-in card's own buttons where the dialog's button goes in the tab order)
            extra = extra.child(
                div()
                    .id("form-card")
                    .tab_index(3)
                    .tab_stop(false)
                    .tab_group()
                    .child(self.card_view(card, &code, look, cx)),
            );
        }
        if let Some(status) = &status {
            extra = extra.child(div().child(status.clone()));
        }
        let card_busy = card
            .as_ref()
            .is_some_and(|c| c.cancel || c.code_box || c.again);
        if !card_busy {
            extra = extra.child(
                kit::suggested("form-submit", button)
                    .tab_index(3)
                    .disabled(busy)
                    .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.form_submit(i, cx))),
            );
        }
        let responses = vec![
            kit::response("form-close", say("common.close", &[]), Response::Plain)
                .tab_index(5)
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
        ];
        kit::alert(
            "account-form",
            heading,
            None,
            Some(extra.into_any_element()),
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    /// Add account's switcher picked (Login, Token, Folder): a card not mid sign-in let go.
    fn pick_source(&mut self, i: usize, s: Source, cx: &mut Context<Self>) {
        if let Some(Overlay::AccountForm(f)) = self.area.overlays.get_mut(i) {
            f.source = s;
            if f.sign_in.is_none() {
                f.card = None;
            }
        }
        cx.notify();
    }

    fn card_view(
        &mut self,
        card: &SignInCard,
        code: &gpui::Entity<gpui_kit::input::InputState>,
        look: Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut col = kit::column()
            .gap(px(6.))
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(look.warning)
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(card.title.clone()),
            );
        if let Some((before, link, after)) = &card.body {
            let mut line = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .when(card.dim, |d| d.opacity(0.6))
                .child(before.clone());
            if let Some((label, url)) = link {
                let u = url.clone();
                line = line.child(
                    div()
                        .id("signin-link")
                        .text_color(look.accent)
                        .cursor_pointer()
                        .child(label.clone())
                        .on_click(move |_, _, cx| cx.open_url(&u)),
                );
            }
            col = col.child(line.child(after.clone()));
        }
        if card.code_box {
            let c = code.clone();
            col = col.child(
                kit::row()
                    .gap(px(6.))
                    .child(div().flex_1().child(Input::new(code)))
                    .child(
                        kit::suggested("code-go", say("common.continue", &[])).on_click(
                            cx.listener(move |this, _, window, cx| {
                                let text = c.read(cx).value().trim().to_owned();
                                c.update(cx, |s, cx| s.set_value("", window, cx));
                                this.sign_in_code(text, cx);
                                if let Some(Overlay::AccountForm(f)) = this.area.overlays.last_mut()
                                    && let Some(card) = f.card.as_mut()
                                {
                                    card.code_sent();
                                }
                            }),
                        ),
                    ),
            );
        }
        if let Some(device) = &card.device_code {
            let d = device.clone();
            col = col.child(
                kit::row()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(22.))
                            .font_family("monospace")
                            .child(device.clone()),
                    )
                    .child(
                        kit::suggested("copy-code", say("common.copy", &[])).cursor_pointer().on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(d.clone()));
                                this.toast(say("subscriptions.code_copied", &[]), cx);
                            },
                        )),
                    ),
            );
        }
        if let Some(note) = &card.note {
            col = col.child(div().opacity(0.6).child(note.clone()));
        }
        let mut buttons = kit::row().gap(px(6.));
        if card.again {
            buttons = buttons.child(
                kit::suggested("signin-again", say("common.try_again", &[])).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.form_submit(this.area.overlays.len() - 1, cx)
                    }),
                ),
            );
        }
        if card.codex && card.device {
            buttons = buttons.child(
                kit::text_button("signin-device", say("subscriptions.device_instead", &[]))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(Overlay::AccountForm(f)) = this.area.overlays.last() {
                            let name = f.name.read(cx).value().to_string();
                            let mut msg = subs::add_msg(&f.provider, Source::Login, &name, "");
                            if let Some(a) = &f.account {
                                msg = subs::sign_in_again_msg(a);
                            }
                            this.start_sign_in(subs::as_device(msg), cx);
                        }
                    })),
            );
        }
        if card.cancel {
            buttons = buttons.child(
                kit::text_button("signin-cancel", say("common.cancel", &[])).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(Overlay::AccountForm(f)) = this.area.overlays.last_mut() {
                            f.sign_in = None;
                            f.card = None;
                        }
                        cx.notify();
                    },
                )),
            );
        }
        col.child(buttons).into_any_element()
    }

    fn form_submit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Overlay::AccountForm(form)) = self.area.overlays.get(i) else {
            return;
        };
        let name = form.name.read(cx).value().trim().to_owned();
        let text = form.text.read(cx).value().trim().to_owned();
        let (kind, provider, source, account, host) = (
            form.kind,
            form.provider.clone(),
            form.source,
            form.account.clone(),
            form.host.clone(),
        );
        let id = account
            .as_ref()
            .map(|a| a.id.clone())
            .unwrap_or_default();
        let msg = match kind {
            FormKind::Add if name.is_empty() => return,
            FormKind::Add if source == Source::Login => {
                self.start_sign_in(subs::add_msg(&provider, source, &name, ""), cx);
                return;
            }
            FormKind::Add if text.is_empty() => return,
            FormKind::Add => subs::add_msg(&provider, source, &name, &text),
            FormKind::Rename if name.is_empty() => return,
            FormKind::Rename => subs::rename_msg(&id, &name),
            FormKind::Token => subs::token_msg(&id, &text),
            FormKind::SignInAgain => {
                if let Some(a) = account {
                    self.start_sign_in(subs::sign_in_again_msg(&a), cx);
                }
                return;
            }
        };
        if let Some(Overlay::AccountForm(f)) = self.area.overlays.get_mut(i) {
            f.busy = true;
            f.status = None;
        }
        let hk = host.key.clone();
        self.call_host::<_, client_core::wire::types::AccountsReply>(
            &host.remote,
            msg,
            cx,
            move |this, reply, _| {
                this.subs_took(&hk, reply.as_ref().map_err(String::as_str));
                let failed = reply
                    .as_ref()
                    .err()
                    .map(String::as_str)
                    .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()));
                match failed {
                    Some(e) => {
                        if let Some(Overlay::AccountForm(f)) = this.area.overlays.last_mut() {
                            f.busy = false;
                            f.status = Some(e.to_owned());
                        }
                    }
                    None => {
                        this.area.overlays.pop();
                    }
                }
            },
        );
    }

    /// A sign-in started on its own connection to the form's host; its card drawn as the host says it goes.
    fn start_sign_in(&mut self, msg: client_core::wire::types::Accounts, cx: &mut Context<Self>) {
        let Some(Overlay::AccountForm(form)) = self.area.overlays.last_mut() else {
            return;
        };
        let codex = form.provider == "codex"
            || form
                .account
                .as_ref()
                .is_some_and(|a| a.provider == client_core::wire::types::AccountProvider::Codex);
        let signing = if form.provider == "antigravity" {
            "subscriptions.antigravity_signing_in"
        } else {
            "sign_in.signing_in"
        };
        form.card = Some(if codex {
            SignInCard::codex(
                form.host.local(),
                msg.method == Some(client_core::wire::types::AccountsMethod::Device),
            )
        } else {
            SignInCard::code(signing)
        });
        form.sign_in = None;
        let host = form.host.clone();
        let Some(address) = self.network.read(|app| {
            app.hosts
                .remotes
                .get(&host.remote)
                .map(|r| r.address.clone())
        }) else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let task = self.runtime.spawn(SignIn::start(address, msg, tx));
        cx.spawn(async move |weak, cx| {
            let started = task.await;
            let ok = weak
                .update(cx, |this, cx| {
                    let Some(Overlay::AccountForm(f)) = this.area.overlays.last_mut() else {
                        return false;
                    };
                    match started {
                        Ok(Ok(s)) => {
                            f.sign_in = Some(Arc::new(tokio::sync::Mutex::new(s)));
                            true
                        }
                        Ok(Err(e)) => {
                            if let Some(card) = f.card.as_mut() {
                                card.ended(Err(&e));
                            }
                            cx.notify();
                            false
                        }
                        Err(e) => {
                            let e = e.to_string();
                            if let Some(card) = f.card.as_mut() {
                                card.ended(Err(&e));
                            }
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            while let Some(event) = rx.recv().await {
                let done = weak
                    .update(cx, |this, cx| {
                        let hk = host.key.clone();
                        let Some(Overlay::AccountForm(f)) = this.area.overlays.last_mut() else {
                            return true;
                        };
                        let Some(card) = f.card.as_mut() else {
                            return true;
                        };
                        let mut end = false;
                        let mut close = false;
                        let mut reply_taken = None;
                        match event {
                            SignInEvent::Line(line) => card.heard(&line),
                            SignInEvent::Login(login) => card.login(&login),
                            SignInEvent::Page(m) => {
                                card.pasted(&m);
                            }
                            SignInEvent::End(reply) => {
                                close = card.ended(reply.as_ref().map_err(String::as_str));
                                f.sign_in = None;
                                end = true;
                                reply_taken = Some(reply);
                            }
                        }
                        if let Some(url) = card.open.take() {
                            cx.open_url(&url);
                        }
                        if let Some(reply) = reply_taken {
                            this.subs_took(&hk, reply.as_ref().map_err(String::as_str));
                        }
                        if close {
                            this.area.overlays.pop();
                        }
                        cx.notify();
                        end
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn sign_in_code(&mut self, code: String, cx: &mut Context<Self>) {
        let Some(Overlay::AccountForm(f)) = self.area.overlays.last() else {
            return;
        };
        let Some(s) = f.sign_in.clone() else { return };
        let _ = self
            .runtime
            .spawn(async move { s.lock().await.code(&code).await });
        cx.notify();
    }

    // ---- alerts and the group editor

    /// Circumvent's picker: which model the permission's handed to, from the chat's host's (the model palette).
    fn circumvent_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(Overlay::Circumvent { chat, request }) = self.area.overlays.get(i) else {
            return div().into_any_element();
        };
        let (chat, request) = (chat.clone(), request.clone());
        let own = self.network.read(|app| app.session(&chat).and_then(|s| s.model.clone().flatten()));
        // (the chat's host's models alone, as its Info lists them: {value, displayName})
        let entries: Vec<super::model_palette::Entry> = self.network.read(|app| {
            app.hosts.remotes.get(&chat.host).and_then(|h| h.info.as_ref()).and_then(|i| i.models.clone()).unwrap_or_default()
        })
        .into_iter()
        .filter_map(|m| {
            let value = m.get("value")?.as_str()?.to_owned();
            let label = m.get("displayName").and_then(serde_json::Value::as_str).unwrap_or(&value).to_owned();
            Some(super::model_palette::Entry { value, label, not_here: None })
        })
        .collect();
        let ink = super::model_palette::Ink { fg: look.fg, dim: look.dim };
        let pick: super::model_palette::Pick = std::rc::Rc::new(move |this, value, _, cx| {
            this.close_overlay(cx);
            this.circumvent(chat.clone(), request.clone(), value, cx);
        });
        // (the chat's own model ticked: where it is now, for the eye; any can be picked)
        let palette = self.model_palette("circumvent", &entries, own.as_deref(), ink, pick, cx);
        let responses = vec![
            kit::response("circumvent-cancel", say("common.cancel", &[]), Response::Plain)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
        ];
        kit::alert(
            "circumvent-pick",
            say("circumvent.button", &[]),
            Some(say("circumvent.pick", &[]).into()),
            Some(div().id("circumvent-models").max_h(px(360.)).overflow_y_scroll().child(palette).into_any_element()),
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    fn alert_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::Alert {
            id,
            heading,
            body,
            choices,
            ..
        } = &self.area.overlays[i]
        else {
            return div().into_any_element();
        };
        let (id, heading, mut body, choices) = (*id, heading.clone(), body.clone(), choices.clone());
        // (Rotate Anyway: what's running, as the Processes page lists it, under a line saying rotating stops them;
        // the host's own words where it lists none, BaudeInternal#616)
        let mut extra = None;
        if let Overlay::Alert { action: AlertAction::RotateAnyway { item, asked, .. }, .. } = &self.area.overlays[i] {
            let (item, asked) = (item.clone(), asked.clone());
            extra = super::side_panel::processes::running_rows(self, &item, &asked, i, cx);
            if extra.is_some() {
                body = Some(say("sidebar.rotate_anyway_stops", &[]));
            }
        }
        let responses = choices
            .into_iter()
            .map(|c| {
                let answer = c.id;
                kit::response(
                    SharedString::from(format!("{id}-{answer}")),
                    c.label,
                    c.kind,
                )
                .cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.alert_answered(i, answer, cx)))
                .into_any_element()
            })
            .collect();
        kit::alert(
            id,
            heading,
            body.map(Into::into),
            extra,
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    /// ⌘↩ (Ctrl+↩ elsewhere): the dialog on top's main button pressed, as GTK's (#1064): an account form's
    /// submit, Send Feedback's Save, an alert's suggested answer.
    pub(super) fn press_main(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.area.overlays.len().checked_sub(1) else {
            return;
        };
        match &self.area.overlays[i] {
            Overlay::AccountForm(_) => self.form_submit(i, cx),
            Overlay::OpenRouter(_) => self.openrouter_submit(i, cx),
            Overlay::Feedback => self.save_feedback(cx),
            Overlay::RowRename { name, .. } | Overlay::NewGroup { name, .. } | Overlay::RenameGroup { name, .. } | Overlay::AddHost { name } => {
                let typed = name.read(cx).value().to_string();
                self.row_entry_answered(i, &typed, cx);
            }
            Overlay::HostFolder { .. } => self.host_folder_open(i, cx),
            Overlay::Alert { choices, .. } => {
                if let Some(answer) = choices
                    .iter()
                    .find(|c| matches!(c.kind, Response::Suggested))
                    .map(|c| c.id)
                {
                    self.alert_answered(i, answer, cx);
                }
            }
            _ => {}
        }
    }

    fn alert_answered(&mut self, i: usize, answer: &str, cx: &mut Context<Self>) {
        if i >= self.area.overlays.len() {
            return;
        }
        let Overlay::Alert { action, .. } = self.area.overlays.remove(i) else {
            return;
        };
        cx.notify();
        match (action, answer) {
            (
                AlertAction::RemoveAccount {
                    host: hk,
                    remote,
                    id: aid,
                },
                "remove",
            ) => {
                self.call_host::<_, client_core::wire::types::AccountsReply>(
                    &remote,
                    subs::remove_msg(&aid),
                    cx,
                    move |this, reply, cx| {
                        if let Some(e) = reply
                            .as_ref()
                            .err()
                            .map(String::as_str)
                            .or_else(|| reply.as_ref().ok().and_then(|r| r.error.as_deref()))
                        {
                            let e = e.to_owned();
                            this.toast(e, cx);
                        }
                        this.subs_took(&hk, reply.as_ref().map_err(String::as_str));
                    },
                );
            }
            (AlertAction::RemoveHost { key }, "remove") => {
                self.network.remove(&key);
            }
            (AlertAction::Quit, "quit") => self.quit_all(true, cx),
            (AlertAction::Fixes { what }, "go") => self.fixes_act(what, cx),
            (AlertAction::DockerRemove { id, context, host }, "remove") => self.docker_remove(&id, &context, &host, cx),
            (AlertAction::KubeDelete { name, namespace, context, server, host, force }, "delete") => self.kube_delete(&name, &namespace, &context, &server, &host, force, cx),
            (AlertAction::RotateAnyway { item, demote, .. }, "go") => self.rotate(item, demote, true, cx),
            (AlertAction::Trash { items }, "trash") => self.trash(items, cx),
            (AlertAction::DismissMany { asks, quiet }, "dismiss") => self.dismiss_many(asks, quiet, cx),
            _ => {}
        }
    }

    fn group_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::GroupEditor {
            host,
            old,
            name,
            picked,
        } = &self.area.overlays[i]
        else {
            return div().into_any_element();
        };
        let (host, old, name, picked) = (host.clone(), old.clone(), name.clone(), picked.clone());
        let state = self
            .area
            .access
            .iter()
            .find(|a| a.host.key == host.key)
            .and_then(|a| a.state.clone());
        let mut rows: Vec<AnyElement> = vec![
            kit::action_row(
                "",
                None,
                vec![],
                vec![div().flex_1().child(Input::new(&name)).into_any_element()],
                look,
            )
            .into_any_element(),
        ];
        for (id, hname) in state.map(|s| s.hosts).unwrap_or_default() {
            let on = picked.contains(&id);
            let id2 = id.clone();
            let check = div()
                .size(px(16.))
                .rounded(px(4.))
                .border_1()
                .border_color(look.fg.opacity(0.4))
                .when(on, |d| d.bg(look.accent));
            rows.push(
                kit::action_row(hname, None, vec![check.into_any_element()], vec![], look)
                    .id(SharedString::from(format!("gcheck-{id}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Overlay::GroupEditor { picked, .. }) =
                            this.area.overlays.get_mut(i)
                        {
                            if !picked.contains(&id2) {
                                picked.push(id2.clone());
                            } else {
                                picked.retain(|p| *p != id2);
                            }
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let mut responses = vec![
            kit::response("group-cancel", say("common.cancel", &[]), Response::Plain)
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
        ];
        if old.is_some() {
            responses.push(
                kit::response(
                    "group-remove",
                    say("common.remove", &[]),
                    Response::Destructive,
                )
                .cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.group_saved(true, cx)))
                .into_any_element(),
            );
        }
        responses.push(
            kit::response("group-save", say("common.save", &[]), Response::Suggested)
                .on_click(cx.listener(|this, _, _, cx| this.group_saved(false, cx)))
                .into_any_element(),
        );
        kit::alert(
            "group-editor",
            say("access.groups", &[]),
            None,
            Some(kit::boxed(rows, look).into_any_element()),
            responses,
            420.,
            look,
        )
        .into_any_element()
    }

    // ---- Send Feedback

    pub(super) fn open_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = DRAFT.with(|d| d.borrow().clone());
        // (markdown formatted as it's typed, kept as markdown: the note's box as the chat's)
        let text = draft.text.clone();
        let note = cx.new(|cx| {
            // (growing with what's written, wrapped at the card's width, as the chat's box: a fixed two-row box
            // scrolled the earlier lines out of sight, BaudeInternal#671, #672)
            let mut state = gpui_kit::input::InputState::new(window, cx)
                .auto_grow(5, 18)
                .styled(super::markdown_input::styler());
            state.set_value(text, window, cx);
            state
        });
        // (typed into at once: the note's box focused as it opens; a menu open under it shut, as one's drawn over
        // every dialog and would take the clicks meant for the note)
        note.update(cx, |s, cx| s.focus(window, cx));
        self.menu = None;
        self.area.drop = None;
        cx.subscribe(&note, |_, _, event, cx| {
            if matches!(event, super::InputEvent::Change) { cx.notify(); }
        }).detach();
        self.area.feedback_note = Some(note);
        self.area
            .overlays
            .retain(|o| !matches!(o, Overlay::Feedback));
        self.area.overlays.push(Overlay::Feedback);
        cx.notify();
    }

    fn feedback_view(
        &mut self,
        look: Look,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(note) = self.area.feedback_note.clone() else {
            return div().into_any_element();
        };
        let text = note.read(cx).value().to_string();
        DRAFT.with(|d| d.borrow_mut().text = text);
        let draft = DRAFT.with(|d| d.borrow().clone());
        let mut strip = kit::row().gap(px(8.));
        for (n, cap) in draft.captures.iter().enumerate() {
            let png = cap.marked_png(look_accent(look));
            let scale = 160. / cap.width.max(cap.height).max(1) as f32;
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("thumb-{n}")))
                    .relative()
                    .cursor_pointer()
                    .child(
                        img(Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            png,
                        )))
                        .w(px(cap.width as f32 * scale))
                        .h(px(cap.height as f32 * scale)),
                    )
                    .child(
                        div()
                            .absolute()
                            .bottom(px(4.))
                            .left(px(4.))
                            .px(px(4.))
                            .rounded(px(4.))
                            .bg(gpui::black().opacity(0.6))
                            .text_color(gpui::white())
                            .text_size(px(11.))
                            .child(cap.tag()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("thumb-x-{n}")))
                            .absolute()
                            .top(px(2.))
                            .right(px(2.))
                            .size(px(20.))
                            .rounded_full()
                            .bg(gpui::black().opacity(0.6))
                            .text_color(gpui::white())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("×")
                            .cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                DRAFT.with(|d| {
                                    let mut d = d.borrow_mut();
                                    if n < d.captures.len() {
                                        d.captures.remove(n);
                                    }
                                });
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.area.overlays.push(Overlay::MarkRegions {
                            at: n,
                            then_feedback: false,
                            drag: None,
                        });
                        cx.notify();
                    })),
            );
        }
        let add = div()
            .id("feedback-add")
            .size(px(28.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(look.fg.opacity(0.08)))
            .child(kit::icon("adwaita/list-add-symbolic.svg", 16.).text_color(look.fg))
            .on_click(cx.listener(|this, _, _, cx| {
                this.area
                    .overlays
                    .retain(|o| !matches!(o, Overlay::Feedback));
                this.capture_pending = true;
                cx.notify();
            }));
        // (a click anywhere on the card puts the caret in the note: the box is only as tall as what's written in it)
        let focus_note = note.clone();
        let card = div()
            .id("feedback-card")
            .relative()
            .cursor_text()
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                focus_note.update(cx, |s, cx| s.focus(window, cx));
            })
            // (⌘↩, Ctrl+↩ elsewhere, saves it, as the dialog's other keys do (press_main): taken before the note's own
            // Enter puts a new line in)
            .capture_action(cx.listener(|this, enter: &gpui_kit::input::Enter, _, cx| {
                if enter.secondary {
                    cx.stop_propagation();
                    this.save_feedback(cx);
                }
            }))
            .w_full()
            .min_w_0()
            .min_h(px(140.))
            .rounded(px(12.))
            .bg(look.card)
            .border_1()
            .border_color(look.border)
            .p(px(8.))
            .pb(px(38.))
            .child(Input::new(&note).appearance(false).w_full())
            .child(kit::row().absolute().bottom(px(6.)).right(px(6.)).child(add)
                .child(self.draft_action(&note, |this, _, cx| this.save_feedback(cx), cx)));
        let attach_on = draft.send_transcript;
        let attach = kit::row()
            .id("feedback-attach")
            .gap(px(8.))
            .cursor_pointer()
            .child(
                div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(look.fg.opacity(0.4))
                    .when(attach_on, |d| d.bg(look.accent)),
            )
            .child(say("feedback.attach_transcripts", &[]))
            .on_click(cx.listener(move |_, _, _, cx| {
                DRAFT.with(|d| d.borrow_mut().send_transcript = !attach_on);
                cx.notify();
            }));
        let body = kit::column()
            .gap(px(10.))
            .px(px(18.))
            .pt(px(12.))
            .pb(px(18.))
            .when(!draft.captures.is_empty(), |c| c.child(strip))
            .child(card)
            .when(self.view.selected_chat.is_some(), |c| c.child(attach));
        let cancel = kit::text_button("feedback-cancel", say("common.cancel", &[])).on_click(
            cx.listener(|this, _, _, cx| {
                DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                this.area
                    .overlays
                    .retain(|o| !matches!(o, Overlay::Feedback));
                cx.notify();
            }),
        );
        let save = kit::suggested("feedback-save", say("common.save", &[]))
            .disabled(!draft.can_save())
            .on_click(cx.listener(|this, _, _, cx| this.save_feedback(cx)));
        let header = kit::header(
            vec![cancel.into_any_element()],
            kit::heading(say("feedback.title", &[])).into_any_element(),
            vec![save.into_any_element()],
        );
        kit::dialog(
            "feedback",
            560.,
            None,
            header,
            body.into_any_element(),
            look,
        )
        .into_any_element()
    }

    fn save_feedback(&mut self, cx: &mut Context<Self>) {
        let mut draft = DRAFT.with(|d| d.borrow().clone());
        if let Some(note) = self.area.feedback_note.clone() {
            draft.text = note.read(cx).value().to_string();
            self.stop_draft(&note);
        }
        if !draft.can_save() { return; }
        let mut context = vec![];
        if let Some(item) = self.view.selected_chat.clone() {
            let title = self
                .network
                .read(|app| {
                    app.hosts
                        .remotes
                        .get(&item.host)
                        .and_then(|r| r.chats.iter().find(|c| c.id == item.id))
                        .and_then(|s| s.title.clone())
                })
                .flatten();
            context.push(format!(
                "- session: {} ({})",
                item.id,
                title.unwrap_or_default()
            ));
        }
        context.push(say(
            "report.folder_line",
            &[("folder", self.cwd.clone().unwrap_or_default().into())],
        ));
        context.push(format!(
            "- app: {}",
            std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        ));
        if draft.send_transcript
            && let Some(text) = self.report(feedback::REPORT_MOST)
        {
            context.extend(feedback::report_lines(&[(
                say("report.the_chat", &[]),
                text,
            )]));
        }
        let accent = look_accent(Look::of(cx));
        let files = feedback::note_files(&draft, &context, accent);
        let task = cx.background_executor().spawn(async move {
            let repo = feedback::issues_repo();
            let saved = feedback::save(files);
            (repo, saved)
        });
        cx.spawn(async move |weak, cx| {
            let (repo, saved) = task.await;
            let _ = weak.update(cx, |this, cx| match saved {
                feedback::Saved::Folder(folder) => {
                    DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                    this.area
                        .overlays
                        .retain(|o| !matches!(o, Overlay::Feedback));
                    this.toast_with(
                        say(
                            if repo.is_some() {
                                "feedback.saved_filing"
                            } else {
                                "feedback.saved"
                            },
                            &[],
                        ),
                        Some((
                            say("feedback.open_folder", &[]),
                            ToastAction::OpenFolder(folder.clone()),
                        )),
                        6,
                        cx,
                    );
                    if let Some(repo) = repo {
                        this.file_feedback(move || feedback::file_issue(&folder, &repo, false), cx);
                    }
                }
                feedback::Saved::Unsaved(unsaved) => match repo {
                    None => this.toast_with(say("feedback.disk_full_kept", &[]), None, 10, cx),
                    Some(repo) => {
                        this.toast_with(
                            say(
                                "feedback.disk_full_filing",
                                &[("repo", repo.clone().into())],
                            ),
                            None,
                            10,
                            cx,
                        );
                        this.file_feedback(move || feedback::file_unsaved(&unsaved, &repo), cx);
                    }
                },
                feedback::Saved::Failed(why) => this.toast(why, cx),
            });
        })
        .detach();
    }

    fn file_feedback(
        &mut self,
        file: impl FnOnce() -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let repo = feedback::issues_repo().unwrap_or_default();
        let task = cx.background_executor().spawn(async move { file() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let said = feedback::filed_said(&repo, &result);
                let button = result.as_ref().ok().map(|url| {
                    (
                        say("feedback.open_issue", &[]),
                        ToastAction::OpenUrl(url.clone()),
                    )
                });
                if result.is_ok() {
                    DRAFT.with(|d| *d.borrow_mut() = feedback::Draft::default());
                    this.area
                        .overlays
                        .retain(|o| !matches!(o, Overlay::Feedback));
                }
                this.toast_with(said, button, if result.is_ok() { 8 } else { 10 }, cx);
            });
        })
        .detach();
    }

    /// The Capture bar, at the window's foot under its content (render puts it there), while a capture's pending.
    pub(super) fn capture_bar(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let cancel = kit::text_button("capture-cancel", say("common.cancel", &[])).on_click(
            cx.listener(|this, _, window, cx| {
                this.capture_pending = false;
                this.open_feedback(window, cx);
            }),
        );
        let capture = kit::suggested("capture-go", say("feedback.capture", &[]))
            .on_click(cx.listener(|this, _, _, cx| this.take_capture(cx)));
        div()
            .w_full()
            .flex_shrink_0()
            .child(
                kit::row()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .bg(look.dialog)
                    .border_t_1()
                    .border_color(look.border)
                    .child(kit::icon("adwaita/camera-photo-symbolic.svg", 16.).text_color(look.fg))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(say("feedback.capture_bar", &[])),
                    )
                    .child(cancel)
                    .child(capture),
            )
            .into_any_element()
    }

    /// Capture pressed: the bar hidden, the window captured (xcap) after 120 ms, then Mark regions over it.
    pub(super) fn take_capture(&mut self, cx: &mut Context<Self>) {
        self.capture_pending = false;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let bounds = weak
                .update(cx, |this, cx| {
                    this.window
                        .update(cx, |_, window, _| {
                            let b = window.bounds();
                            let s = window.scale_factor();
                            (
                                (f32::from(b.origin.x) * s) as i32,
                                (f32::from(b.origin.y) * s) as i32,
                                (f32::from(b.size.width) * s) as i32,
                                (f32::from(b.size.height) * s) as i32,
                            )
                        })
                        .unwrap_or_default()
                })
                .unwrap_or_default();
            let shot = cx
                .background_executor()
                .spawn(async move { super::capture::window_png(bounds) })
                .await;
            let _ = weak.update(cx, |this, cx| match shot {
                Some((png, w, h)) => {
                    let at = DRAFT.with(|d| {
                        let mut d = d.borrow_mut();
                        d.captures.push(feedback::Capture {
                            png,
                            width: w,
                            height: h,
                            items: vec![],
                            regions: vec![],
                        });
                        d.captures.len() - 1
                    });
                    this.area.overlays.push(Overlay::MarkRegions {
                        at,
                        then_feedback: true,
                        drag: None,
                    });
                    cx.notify();
                }
                None => this.toast("Couldn't capture the window", cx),
            });
        })
        .detach();
    }

    fn regions_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::MarkRegions {
            at,
            then_feedback,
            drag,
        } = &self.area.overlays[i]
        else {
            return div().into_any_element();
        };
        let (at, then_feedback, drag) = (*at, *then_feedback, *drag);
        let Some(cap) = DRAFT.with(|d| d.borrow().captures.get(at).cloned()) else {
            return div().into_any_element();
        };
        // (fitted whole into 1060 × 660)
        let (bw, bh) = (1060f32, 660f32);
        let s = (bw / cap.width.max(1) as f32).min(bh / cap.height.max(1) as f32);
        let (w, h) = (cap.width as f32 * s, cap.height as f32 * s);
        let mut pic = div()
            .id("regions-pic")
            .relative()
            .w(px(w))
            .h(px(h))
            .cursor(gpui::CursorStyle::Crosshair)
            .child(
                img(Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    cap.png.clone(),
                )))
                .size_full(),
            );
        for (n, (x, y, rw, rh)) in cap.regions.iter().enumerate() {
            let (x, y, rw, rh) = (*x as f32 * s, *y as f32 * s, *rw as f32 * s, *rh as f32 * s);
            pic = pic
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(rw))
                        .h(px(rh))
                        .border_2()
                        .border_color(look.accent)
                        .rounded(px(3.)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x + rw - 22.))
                        .top(px(if y >= 22. { y - 20. } else { y }))
                        .px(px(5.))
                        .bg(look.accent)
                        .text_color(gpui::white())
                        .text_size(px(12.))
                        .child((n + 1).to_string()),
                );
        }
        if let Some((x0, y0, x1, y1)) = drag {
            pic = pic.child(
                div()
                    .absolute()
                    .left(px(x0.min(x1)))
                    .top(px(y0.min(y1)))
                    .w(px((x1 - x0).abs()))
                    .h(px((y1 - y0).abs()))
                    .border_2()
                    .border_color(look.accent),
            );
        }
        let pic = pic
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    let p = ev.position;
                    if let Some(Overlay::MarkRegions { drag, .. }) = this.area.overlays.get_mut(i) {
                        *drag = Some((
                            f32::from(p.x),
                            f32::from(p.y),
                            f32::from(p.x),
                            f32::from(p.y),
                        ));
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                if let Some(Overlay::MarkRegions { drag: Some(d), .. }) =
                    this.area.overlays.get_mut(i)
                {
                    d.2 = f32::from(ev.position.x);
                    d.3 = f32::from(ev.position.y);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseUpEvent, window, cx| {
                    let Some(Overlay::MarkRegions { drag, .. }) = this.area.overlays.get_mut(i)
                    else {
                        return;
                    };
                    let Some((x0, y0, _, _)) = drag.take() else {
                        return;
                    };
                    let (x1, y1) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    // (the picture's place on screen: centred in the window under the header)
                    let size = window.viewport_size();
                    let left = (f32::from(size.width) - w) / 2.;
                    let top = (f32::from(size.height) - h) / 2. + 30.;
                    let to = |x: f32, y: f32| {
                        (
                            ((x - left) / s).clamp(0., cap.width as f32),
                            ((y - top) / s).clamp(0., cap.height as f32),
                        )
                    };
                    let (a, b) = (to(x0.min(x1), y0.min(y1)), to(x0.max(x1), y0.max(y1)));
                    let (rw, rh) = ((b.0 - a.0).round() as i32, (b.1 - a.1).round() as i32);
                    if rw > 4 && rh > 4 {
                        DRAFT.with(|d| {
                            if let Some(c) = d.borrow_mut().captures.get_mut(at) {
                                c.regions
                                    .push((a.0.round() as i32, a.1.round() as i32, rw, rh));
                            }
                        });
                    }
                    cx.notify();
                }),
            );
        let clear = kit::text_button("regions-clear", say("common.clear", &[])).on_click(
            cx.listener(move |_, _, _, cx| {
                DRAFT.with(|d| {
                    if let Some(c) = d.borrow_mut().captures.get_mut(at) {
                        c.regions.clear();
                    }
                });
                cx.notify();
            }),
        );
        let done = kit::suggested("regions-done", say("common.done", &[])).on_click(cx.listener(
            move |this, _, window, cx| {
                this.area.overlays.remove(i);
                if then_feedback {
                    this.open_feedback(window, cx);
                }
                cx.notify();
            },
        ));
        let header = kit::header(
            vec![clear.into_any_element()],
            kit::heading(say("feedback_regions.title", &[])).into_any_element(),
            vec![done.into_any_element()],
        );
        let body = kit::column()
            .items_center()
            .gap(px(6.))
            .child(kit::dim(say("feedback_regions.hint", &[]), look))
            .child(pic);
        kit::dialog(
            "mark-regions",
            1100.,
            Some(760.),
            header,
            body.into_any_element(),
            look,
        )
        .into_any_element()
    }

    /// A scene's dialog, page or menu (--open): as the GTK app's dialogs::open_scene.
    pub(super) fn open_scene(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (what, arg) = what
            .split_once(':')
            .map_or((what, None), |(a, b)| (a, Some(b.to_owned())));
        let host = self
            .network
            .read(|app| {
                app.hosts
                    .remotes
                    .values()
                    .find(|r| r.mine())
                    .map(|r| r.key.clone())
            })
            .unwrap_or_default();
        match what {
            // (settings:PAGE:end: scrolled to its end once it's drawn, a shot's of its last rows)
            "settings" => {
                // (settings:PAGE:at=PX: scrolled that far down, for a shot of a part in its middle)
                let at = arg.as_deref().and_then(|a| a.rsplit_once(":at=")).and_then(|(page, px)| Some((page.to_owned(), px.parse::<f32>().ok()?)));
                let (page, end) = match (&at, arg.as_deref().and_then(|a| a.strip_suffix(":end"))) {
                    (Some((page, _)), _) => (Some(page.clone()), false),
                    (None, Some(page)) => (Some(page.to_owned()), true),
                    (None, None) => (arg.clone(), false),
                };
                self.open_settings(page.as_deref(), window, cx);
                if end || at.is_some() {
                    let scroll = self.area.settings_scroll.clone();
                    let down = at.map(|(_, px)| px);
                    cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(Duration::from_millis(1500)).await;
                        match down {
                            Some(px) => scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(-px))),
                            None => scroll.scroll_to_bottom(),
                        }
                        let _ = cx.update(|cx| cx.refresh_windows());
                    })
                    .detach();
                }
            }
            // (Settings → Subscriptions' Add Subscription chooser, and its OpenRouter form, on the first host here (C-694))
            "add-kind" => {
                self.open_settings(Some("subscriptions"), window, cx);
                self.area.overlays.push(Overlay::AddKind { host: 0 });
                cx.notify();
            }
            "openrouter" => {
                self.open_settings(Some("subscriptions"), window, cx);
                if let Some(host) = self.hosts_here().into_iter().next() {
                    let (_, on) = self.openrouter_state(&host);
                    self.openrouter_form(&host, on, window, cx);
                }
            }
            // (an update's confirmation, as Update to <version> opens it; checkout: off a checkout's own build)
            "update-dialog" => self.ask_update(super::app_update::preview_ready(arg.as_deref() == Some("checkout")), cx),
            "find" => {
                self.on_open_find(&super::main_menu::OpenFind, window, cx);
                if let Some(input) = self.find_input() {
                    let words = arg.clone().unwrap_or_default();
                    input.update(cx, |s, cx| s.set_value(words.clone(), window, cx));
                    self.find_look(&words, cx);
                }
            }
            "inbox" => self.show_inbox(cx),
            // (transcript-search[:QUERY]: ⌘⇧F, what's typed searched)
            "transcript-search" => self.open_transcript_search(arg.as_deref().unwrap_or_default(), window, cx),
            // (docker[:<page>[,select|logs|logs:<name>|remove|filter:<n>]]: ☰ → Docker on this machine's host)
            // (kube[:<context>[,<page resource>[,select|logs|delete|owner]]]: ☰ → Kubernetes on this machine's host)
            "kube" => self.open_kube(None, Some(super::resources::kube::scene_ask(arg.as_deref())), window, cx),
            "docker" => self.open_docker(None, Some(super::resources::docker::scene_ask(arg.as_deref())), window, cx),
            // (the Inbox's first ask opened on its own page, once its asks are read)
            "inbox-ask" => {
                self.inbox_inputs.open_first = true;
                // (inbox-ask:history: its earlier versions unfolded)
                self.inbox_inputs.history = arg.as_deref() == Some("history");
                self.show_inbox(cx);
            }
            "shared" => self.show_aside(super::Aside::Shared, cx),
            // (☰ → Ongoing Feedback: fixes_page)
            "fixes" => self.open_fixes(cx),
            "meta" => self.show_aside(super::Aside::Meta, cx),
            // (Meta's page with what show draws under its reply: Open <this host>, its changelog's link)
            "meta-host" => {
                if let Some(key) = self.frame.local.clone() {
                    self.meta.shown = super::meta_page::Shown::Host(key);
                }
                self.show_aside(super::Aside::Meta, cx)
            }
            // (meta-form:NAME: Meta's page with that form up, pinned over its box)
            "meta-form" => {
                let name = arg.unwrap_or_else(|| "add_host".into());
                if let Err(why) = self.meta_form_open("scene", &name, &Default::default(), window, cx) {
                    self.toast(why, cx);
                }
                self.show_aside(super::Aside::Meta, cx)
            }
            "meta-changelog" => {
                self.meta.shown = super::meta_page::Shown::Changelog;
                self.show_aside(super::Aside::Meta, cx)
            }
            "changelog" => self.open_changelog(None, cx),
            "mesh" => self.open_mesh(cx),
            "feedback" => self.open_feedback(window, cx),
            // (☰ → Databases on this machine's host; databases:select, :rows, :find:TEXT once its cards are in)
            "databases" => {
                self.db_scene = arg.clone().filter(|a| a != "sample").map(|a| a.strip_prefix("sample:").map(str::to_owned).unwrap_or(a));
                self.open_databases(None, window, cx);
                // (databases:sample: a made-up schema drawn, no server needed)
                if arg.as_deref().is_some_and(|a| a == "sample" || a.starts_with("sample:")) {
                    self.databases_sample();
                }
            }
            // (Open a folder on <host>, for the open chat's host as if it were another's)
            "host-folder" => {
                if let Some(host) = self.view.selected_chat.as_ref().map(|i| i.host.clone()).or_else(|| self.host_for_new()) {
                    self.ask_host_folder(host, window, cx);
                }
            }
            // (the host menu's Add Host… dialog open)
            "add-host" => self.ask_add_host(window, cx),
            "capture" => {
                self.capture_pending = true;
                cx.notify();
            }
            "menu" => {
                self.menu = Some(super::Menu::Main);
                // (menu:ACTION: that view's row's host caret opened too, its host list, e.g. menu:terminal)
                if let Some(name) = arg.as_deref() {
                    self.host_list_opened(window, cx);
                    self.area.drop = Some(format!("family-{name}"));
                }
                cx.notify();
            }
            // (the header's subscription picker opened, when there's one: account_menu.rs)
            "account-menu" => {
                self.menu = Some(super::Menu::Account);
                cx.notify();
            }
            // (meta-model[:Q]: Settings → Meta's Model opened, Q typed in its search: the same palette)
            "meta-model" => {
                self.open_settings(Some("meta"), window, cx);
                self.area.drop = Some("meta-model".to_owned());
                let words = arg.clone().unwrap_or_default();
                self.model_search.update(cx, |input, cx| {
                    input.set_value(words, window, cx);
                    input.focus(window, cx);
                });
                cx.notify();
            }
            // (model-menu[:Q]: the header's model palette opened, Q typed in its search: model_palette.rs)
            "model-menu" => {
                self.menu = Some(super::Menu::Model);
                let words = arg.clone().unwrap_or_default();
                self.model_search.update(cx, |input, cx| {
                    input.set_value(words, window, cx);
                    input.focus(window, cx);
                });
                cx.notify();
            }
            // (a message box with Markdown typed in: the chat's, a side question's, an Inbox ask's reply, the
            // feedback note; the side question's and the reply's made as their page is drawn, so filled after)
            "compose" => {
                let sample = client_core::markdown_box::SAMPLE;
                let which = arg.clone().unwrap_or_else(|| "chat".into());
                match which.as_str() {
                    "feedback" => {
                        DRAFT.with(|d| d.borrow_mut().text = sample.to_owned());
                        self.open_feedback(window, cx);
                    }
                    "side" | "inbox" => {
                        if which == "side" {
                            self.show_page(client_core::side_panel::Page::SideQuestions, cx);
                        } else {
                            self.show_inbox(cx);
                        }
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                            let _ = this.update_in(cx, |this, window, cx| {
                                let input = if which == "side" {
                                    this.side.lists.ask.clone()
                                } else {
                                    this.inbox_inputs.writes.values().next().cloned()
                                };
                                if let Some(input) = input {
                                    input.update(cx, |s, cx| s.set_value(sample, window, cx));
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                    _ => {
                        self.composer.update(cx, |s, cx| s.set_value(sample, window, cx));
                    }
                }
                cx.notify();
            }
            "menu-hosts" | "menu-new-host" => {
                self.host_list_opened(window, cx);
                self.menu = Some(if what == "menu-new-host" { super::Menu::Host } else { super::Menu::Hosts });
                cx.notify();
            }
            "bot-settings" => {
                self.open_bot_settings(&host, arg.as_deref().unwrap_or_default(), window, cx)
            }
            "chat-access" => {
                let id = arg.unwrap_or_default();
                let title = self
                    .network
                    .read(|app| {
                        let s = app
                            .hosts
                            .remotes
                            .get(&host)?
                            .chats
                            .iter()
                            .find(|c| c.id == id)?;
                        s.bot
                            .as_ref()
                            .and_then(Option::as_ref)
                            .map(|b| b.name.as_str())
                            .or(s.title.as_ref().and_then(Option::as_deref))
                            .map(str::to_owned)
                    })
                    .unwrap_or_default();
                self.open_chat_access(&host, &id, &title, window, cx);
            }
            "waiting-for" => {
                self.area.overlays.push(Overlay::WaitingFor {
                    host: Some(host),
                    initial: None,
                    own: vec![],
                });
                cx.notify();
            }
            // (Settings → Subscriptions → Add Subscription's account form, its provider's: claude unless given)
            "add-account" => {
                let picked = self.picked_host();
                let provider = arg.unwrap_or_else(|| "claude".into());
                self.account_form(&picked, FormKind::Add, &provider, None, window, cx);
                cx.notify();
            }
            "quit" => self.quit_all(false, cx),
            _ => eprintln!("baude: no scene {what}"),
        }
    }
}

fn look_accent(look: Look) -> [f32; 3] {
    let rgba = gpui::Rgba::from(look.accent);
    [rgba.r, rgba.g, rgba.b]
}

/// Record opened on what (the one running here handed it, else one started); why it couldn't be, or that it went as
/// it started, said with toast on this.
pub(super) fn launch_record<T: 'static>(
    this: &mut T,
    what: client_core::record_launch::Open,
    cx: &mut Context<T>,
    toast: fn(&mut T, String, &mut Context<T>),
) {
    match client_core::record_launch::open(what) {
        Err(why) => toast(this, why, cx),
        Ok(None) => {}
        Ok(Some(mut child)) => {
            cx.spawn(async move |weak, cx| {
                for _ in 0..client_core::record_launch::RECORD_DIED_S * 2 {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if child.try_wait().ok().flatten().is_some() {
                        if let Some(said) = client_core::record_launch::died(&mut child) {
                            let _ = weak.update(cx, |this, cx| toast(this, said, cx));
                        }
                        break;
                    }
                }
            })
            .detach();
        }
    }
}

thread_local! {
    /// What the last process kept across its restart, taken once as the app starts (every window it opens gets its
    /// drafts; the windows after the first are opened from it: restart::others).
    static RESTORED: std::cell::RefCell<Option<restart::RestartState>> = const { std::cell::RefCell::new(None) };
}

/// The last process's kept state taken (as the app starts, before its windows): the first window's (its chat wells)
/// and the windows after it.
pub(super) fn take_restored() -> (Option<restart::WindowState>, Vec<restart::WindowState>) {
    let state = restart::take();
    let first = state.as_ref().and_then(|s| s.windows.first().cloned());
    let others = state.as_ref().map(|s| restart::others(s).to_vec()).unwrap_or_default();
    RESTORED.with_borrow_mut(|r| *r = state);
    (first, others)
}

fn restored() -> Option<restart::RestartState> {
    RESTORED.with_borrow(Clone::clone)
}
