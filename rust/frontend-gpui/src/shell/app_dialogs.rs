//! The dialogs over the GPUI window: Changelog, Mesh (Update, Rename, Remove), Waiting For,
//! Send Feedback (its Capture bar and Mark regions), Bot Settings, a chat's Access, Add Subscription and the account
//! forms with their sign-in card, the alerts; ☰'s app section (Restart Baude, Restart Daemon, Quit Baude, Copy
//! Transcript for an Issue, Open in Record, Read-only session); the toasts.

#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use std::{sync::Arc, time::Duration};

use client_core::{
    access_rules as ar, bot_settings,
    copy::say,
    feedback, host_filter, restart,
    transcript_report,
};
use gpui::{
    AnyElement, AppContext, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};
use gpui_kit::{Disableable, input::Input};

use frontend_gpui::host_pages::HostPagesOps as _;
use frontend_gpui::meta_forms::MetaFormsOps as _;
use super::{
    Shell,
    area::{AlertAction, Choice, Overlay, ToastAction},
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
                Overlay::Palette => frontend_gpui::palette::PaletteOps::palette_view(self, look, cx),
                Overlay::TranscriptSearch => self.transcript_search_view(look, cx),
                Overlay::Changelog { .. } => self.changelog_view(i, look, cx),
                Overlay::Mesh => self.mesh_view(look, cx),
                Overlay::Restart(shown) => {
                    let key = shown.key().to_owned();
                    frontend_gpui::app_dialogs_ui::restart_dialog(self, &key, look, cx)
                }
                Overlay::Feedback => frontend_gpui::feedback_ui::dialog(self, look, cx),
                Overlay::MarkRegions => frontend_gpui::feedback_ui::regions(self, look, cx),
                Overlay::BotSettings { .. } => self.bot_view(i, look, cx),
                Overlay::ChatAccess { .. } => self.chat_access_view(i, look, cx),
                Overlay::SubDialog => frontend_gpui::host_pages::HostPagesOps::sub_dialog_view(self, look, cx).unwrap_or_else(|| div().into_any_element()),
                Overlay::Alert { .. } => self.alert_view(i, look, cx),
                Overlay::Circumvent { .. } => self.circumvent_view(i, look, cx),
                Overlay::Bookmark(_) => self.bookmark_view(i, look, cx),
                Overlay::Update(..) => self.update_dialog_view(i, look, window, cx),
                Overlay::GroupEditor => frontend_gpui::host_pages::HostPagesOps::group_view(self, look, cx).unwrap_or_else(|| div().into_any_element()),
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
        // (a dialog opened with nothing focused: focus put in it, so its keys reach it; one that only asks, whatever
        // had it: what's typed isn't the chat's behind it, nor its Enter a message sent)
        let asks = matches!(self.area.overlays.last(), Some(Overlay::Alert { .. }))
            && !self.overlay_focus.contains_focused(window, cx);
        if asks || !self.area.overlays.is_empty() && window.focused(cx).is_none() {
            window.focus(&self.overlay_focus, cx);
        }
        // (one that says a restart's paused goes with that: it was let go of elsewhere, or the host has restarted)
        self.area.toasts.retain(|t| t.pausing.as_ref().is_none_or(|p| p.pausing()));
        if !self.area.toasts.is_empty() {
            let mut col = kit::column().gap(px(8.)).items_center();
            let toasts: Vec<_> = self.area.toasts.iter().map(|t| (t.text.clone(), t.button.clone(), t.at)).collect();
            for (i, (text, button, at)) in toasts.into_iter().enumerate() {
                let b = button.map(|(label, action)| {
                    kit::text_button(SharedString::from(format!("toast-{i}")), label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toast_action(action.clone(), window, cx);
                            // (its button pressed, it's done with; after, for a pause it keeps to be the dialog's first)
                            this.area.toasts.retain(|t| t.at != at);
                            cx.notify();
                        }))
                        .into_any_element()
                });
                // (a pause it keeps is let go of with it)
                let close = kit::toast_close(SharedString::from(format!("toast-close-{i}"))).on_click(cx.listener(move |this, _, _, cx| {
                    this.area.toasts.retain(|t| t.at != at);
                    cx.notify();
                }));
                col = col.child(kit::toast(text, b, close));
            }
            // (a paused restart's stays up: over the message box, not on it)
            let up = if self.area.toasts.iter().any(|t| t.pausing.is_some()) { 84. } else { 24. };
            out.push(
                div()
                    .absolute()
                    .bottom(px(up))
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
    /// last to the first (libadwaita's dialogs); else the window's next stop, as Root's Tab.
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

    pub(super) fn toast_action(&mut self, action: ToastAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            ToastAction::OpenUrl(url) => cx.open_url(&url),
            ToastAction::OpenDependencies => {
                self.area.toasts.retain(|t| !matches!(t.button, Some((_, ToastAction::OpenDependencies))));
                self.open_voice_dependencies(window, cx);
            }
            ToastAction::OpenFolder(path) => cx.open_url(&format!("file://{}", path.display())),
            ToastAction::RestoreGroups(before, picked, used) => {
                if used.replace(true) {
                    return;
                }
                for button in self.area.toasts.iter_mut().map(|t| &mut t.button)
                    .chain(self.area.recent.iter_mut().map(|n| &mut n.button))
                {
                    if matches!(button, Some((_, ToastAction::RestoreGroups(_, _, flag))) if flag.get()) {
                        *button = None;
                    }
                }
                if picked {
                    self.view.sidebar_groups.insert(before.name().to_owned());
                }
                if let Some(file) = &self.area.file {
                    let _ = file.update(|s| before.clone().restore(s));
                }
                self.refresh(cx);
            }
            ToastAction::WaitingFor(host) => {
                frontend_gpui::app_dialogs_ui::AppDialogsHost::ad_restart_host(self, host, cx);
            }
        }
    }

    /// The hosts whose restarts a toast keeps paused asked where they stand while it's up, as a dialog's is: the pause
    /// is sent again after a reconnect, and the toast goes once no restart's pending.
    fn keep_paused(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(client_core::mesh_versions::LOOK_S)).await;
                let kept = weak.update(cx, |this, cx| {
                    let keys: Vec<String> =
                        this.area.toasts.iter().filter_map(|t| t.pausing.as_ref()).map(|p| p.key().to_owned()).collect();
                    for key in &keys {
                        let (network, key) = (this.network.clone(), key.clone());
                        this.runtime.spawn(async move { client_core::restart_status::look(&network, &key).await });
                    }
                    cx.notify();
                    !keys.is_empty()
                });
                if !kept.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    // ---- Changelog

    pub(super) fn open_changelog(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        client_core::counters::add(client_core::wire::types::TelemetryCountKind::Screen, "Changelog.dialog", None);
        self.area.overlays.push(Overlay::Changelog {
            log: frontend_gpui::app_dialogs_ui::Changelog::load(commit, cx),
            all: false,
        });
        cx.notify();
    }

    fn changelog_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Overlay::Changelog { log, all } = &self.area.overlays[i] else {
            return div().into_any_element();
        };
        let (log, all) = (log.clone(), *all);
        // (frontend_gpui::app_dialogs_ui's, Record's too)
        let (title, subtitle) = log.title();
        let body = frontend_gpui::app_dialogs_ui::changelog_body(&log, all, look, cx, move |this: &mut Shell, _| {
            if let Some(Overlay::Changelog { all, .. }) = this.area.overlays.get_mut(i) {
                *all = true;
            }
        });
        self.simple_dialog(
            "changelog",
            640.,
            Some(720.),
            kit::window_title(title, Some(subtitle.into()), look).into_any_element(),
            vec![],
            body,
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
        client_core::counters::add(client_core::wire::types::TelemetryCountKind::Screen, "MeshVersions.dialog", None);
        self.area.overlays.push(Overlay::Mesh);
        self.tick_area(cx);
        frontend_gpui::app_dialogs_ui::watch_restarts(self, cx);
        cx.notify();
    }

    fn mesh_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        // (frontend_gpui::app_dialogs_ui's, Record's too)
        let (body, end) = frontend_gpui::app_dialogs_ui::mesh_body(self, look, cx);
        self.simple_dialog(
            "mesh",
            640.,
            Some(720.),
            kit::heading(say("mesh_versions.title", &[])).into_any_element(),
            end,
            body,
            look,
            cx,
        )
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
            Overlay::RowRename { item, bot, original, .. } => self.rename_row(item, bot, &original, typed, cx),
            Overlay::NewGroup { chat, .. } => self.new_group(chat, typed),
            Overlay::RenameGroup { old, .. } => self.rename_group(&old, typed, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Add Host…: another machine's host by where ssh goes, which runs Baude's host there; kept from then on, reached or
    /// not.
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

    // ---- restarts, quit, copy, record, read-only

    /// ☰ → Restart Baude: this process replaced by a fresh one that puts the window back, drafts too.
    pub(super) fn restart_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ready) = client_core::app_update::suite_restart("baude") {
            self.confirm_update(ready, true, cx);
        } else {
            self.restart_onto(None, window, cx);
        }
    }

    /// Capture pending host text before flushing the composer for restart.
    fn restart_part(&self, kept: Kept, drafts: &mut restart::RestartDrafts, cx: &gpui::App) -> restart::WindowState {
        let typed = self.draft_put.clone().unwrap_or_else(|| self.composer.read(cx).value().to_string());
        self.keep_unsent(drafts);
        drafts.attached.extend(self.attachments.iter().flat_map(|(chat, held)| held.iter().map(|h| (chat.clone(), h.attached().into()))));
        drafts.window(
            self.view.selected_chat.clone(), typed.clone(), self.pending_restart(),
            self.drafts.iter().map(|(chat, text)| (chat.clone(), text.to_string())),
        );
        let window = restart::WindowState {
            cwd: self.cwd.clone().unwrap_or_default(),
            session: self.well_chat(super::wells::MAIN).map(|c| c.id),
            size: kept.map(|k| k.0),
            position: kept.map(|k| k.1),
            maximized: kept.is_some_and(|k| k.2),
            panel: self.view.side_panel_open,
            // (its panes: chats, terminals and browsers opened again where they were, the one with the keys said)
            layout: self.kept_layout(cx),
            wells: Vec::new(),
            active: super::wells::MAIN,
            inbox: self.inbox_state(),
            dictation: None,
            unfinished: self.kept_unfinished(cx),
            new_session: (self.view.selected_chat.is_none() && self.active_well() == super::wells::MAIN && !typed.trim().is_empty())
                .then_some(typed),
        };
        window
    }

    /// What's written in the Memory and Shared pages saved now, or kept for the next run: the app's quitting, or
    /// becoming another program, which no quit handler hears of.
    pub(super) fn stop_pages(&mut self, cx: &mut Context<Self>) {
        for pane in self.shared.iter().chain(&self.side.memory.pane).cloned().collect::<Vec<_>>() {
            pane.update(cx, |p, cx| p.stop(cx));
        }
    }

    /// Restarted, onto program if given (an update's, app_update.rs), else this one: every window put back (this one
    /// first, from the arguments; the rest as the app starts: restart::others), each with its chat, size and panel,
    /// every draft, and a dictation going, as ☰ → Restart Baude does.
    pub(super) fn restart_onto(&mut self, program: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let mut drafts = restart::RestartDrafts::default();
        // (first: its last words are the draft's)
        let mut dictations = vec![self.hold_dictation(window, cx)];
        let mut windows = vec![restart::WindowState { dictation: dictations[0].kept.clone(), ..self.restart_part(kept(window), &mut drafts, cx) }];
        self.leave_draft(cx);
        self.stop_pages(cx);
        let me = cx.entity_id();
        let others: Vec<_> = super::meta_page::windows().into_iter().filter_map(|w| w.upgrade()).filter(|s| s.entity_id() != me).collect();
        for other in &others {
            let handle = other.read(cx).window;
            let (place, held) = handle
                .update(cx, |_, w, cx| (kept(w), other.update(cx, |s, cx| s.hold_dictation(w, cx))))
                .unwrap_or_default();
            windows.push(restart::WindowState { dictation: held.kept.clone(), ..other.read(cx).restart_part(place, &mut drafts, cx) });
            dictations.push(held);
            other.update(cx, |s, cx| {
                s.leave_draft(cx);
                s.stop_pages(cx);
            });
        }
        let mut state = drafts.finish(windows);
        state.held_update = super::app_update::held();
        let error = match restart::keep(&state) {
            Ok(()) => {
                let args = restart::window_args(&state.windows[0]);
                let error = match &program {
                    Some(program) => restart::exec_at(program, &args),
                    None => restart::exec_self(&args),
                };
                restart::forget();
                error
            }
            Err(error) => error,
        };
        // (still here: what was being dictated goes on)
        let mut dictations = dictations.into_iter();
        self.dictation_stays(dictations.next().unwrap_or_default(), window, cx);
        for (other, held) in others.iter().zip(dictations) {
            let handle = other.read(cx).window;
            let _ = handle.update(cx, |_, w, cx| other.update(cx, |s, cx| s.dictation_stays(held, w, cx)));
        }
        self.toast(error.to_string(), cx);
    }

    /// A restart's drafts put back, and what was attached with them.
    pub(super) fn restored_drafts(&mut self, new_session: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.view.selected_chat.as_ref().map(|chat| chat.id.as_str());
        if let Some(text) = new_session {
            self.composer.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        RESTORED.with_borrow_mut(|state| {
            if let Some(state) = state {
                for (chat, text) in restart::window_drafts(state, session) {
                    self.drafts.insert(chat.clone(), text.to_owned().into());
                }
                for (chat, file) in state.take_attached(session) {
                    self.attachments.entry(chat).or_default().extend(file.attached().map(super::attachments::Held::of));
                }
            }
        });
    }

    /// ☰ → Restart Daemon (frontend_gpui::app_dialogs_ui's, Record's too).
    pub(super) fn restart_daemon(&mut self, cx: &mut Context<Self>) {
        frontend_gpui::app_dialogs_ui::restart_daemon(self, cx);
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
        let selected = self.view.selected_chat.clone();
        let make = self.report_job(transcript_report::REPORT_MOST);
        let task = cx.background_executor().spawn(async move {
            make.and_then(|report| report()).unwrap_or_else(|| say("report.nothing_said", &[]) + "\n")
        });
        // A second Copy supersedes an unfinished one.
        self.report_copy = Some(cx.spawn(async move |weak, cx| {
            let text = task.await;
            let _ = weak.update(cx, |this, cx| {
                if this.view.selected_chat == selected {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    this.toast(say("window.transcript_copied", &[]), cx);
                }
            });
        }));
    }

    /// Take only a shared snapshot under the network lock. Decode it after release.
    fn report_job(&self, most: usize) -> Option<impl FnOnce() -> Option<String> + Send + 'static> {
        let item = self.view.selected_chat.clone()?;
        let (transcript, session, host) = self.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host)?;
            let transcript = remote.transcripts.get(&item.id)?.clone();
            let session = remote.chats.iter().find(|c| c.id == item.id).cloned();
            let host = if remote.mine() {
                host_filter::this_machine()
            } else {
                remote.label().unwrap_or(&remote.key).to_owned()
            };
            Some((transcript, session, host))
        })?;
        Some(move || {
            let (entries, init) = transcript_report::read(&transcript);
            if entries.is_empty() {
                return None;
            }
            let picked = session
                .as_ref()
                .and_then(|s| s.model.as_ref().and_then(Option::as_deref));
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
            let model = init.model.as_deref().filter(|s| !s.is_empty()).or(picked).unwrap_or("default");
            let context = session.as_ref().and_then(|s| s.context.as_ref()?.as_ref())
                .and_then(|usage| client_core::chat::context_count(usage).map(|(count, _)| count));
            let head = transcript_report::head(
                Some(&item.id),
                model,
                picked,
                effort,
                mode,
                &host,
                account,
                cwd,
                init.claude_code_version.as_deref().unwrap_or_default(),
                context.as_deref(),
                &init.tools,
            );
            Some(transcript_report::report(&head, entries, most))
        })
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

    /// Whether read-only is on and whether the host requires it (archive or active Desktop writer).
    pub(super) fn read_only(&self) -> (bool, bool) {
        if client_core::main_menu::active_elsewhere(self.current()) {
            return (true, true);
        }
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
        client_core::main_menu::read_only_state(&self.area.settings, &item.id, archived)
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
        // (the name focused as it opens)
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
            Some(png) => img(frontend_gpui::picture::source_in(&std::sync::Arc::new(png.into()), px(64.)))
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
        let choose = kit::dialog_button("bot-choose", say("bot_settings.choose_picture", &[]))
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
            kit::dialog_button("bot-remove", say("bot_settings.remove_picture", &[]))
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
        if self.area.pages.access_text.is_none() {
            self.area.pages.access_text = Some(self.input("", "", window, cx));
        }
        let request = std::sync::Arc::new(());
        self.area.overlays.push(Overlay::ChatAccess {
            request: request.clone(),
            host: host.to_owned(),
            session: session.to_owned(),
            title: title.to_owned(),
            state: None,
        });
        self.call_host::<_, client_core::wire::types::AccessReply>(
            host,
            ar::chat_msg(session),
            cx,
            move |this, reply, cx| {
                this.chat_access_took(&request, reply.map(|r| ar::state_from_access(&r)), cx)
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
                this.area.pages.access_typing = None;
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
        .filter(|m| !m.value.is_empty())
        .map(|m| {
            let label = client_core::models::RawModel::from(&m).name();
            super::model_palette::Entry { slug: m.resolved_model.unwrap_or_else(|| client_core::models::slug(&m.value).to_owned()), value: m.value, label, not_here: None }
        })
        .collect();
        let ink = super::model_palette::Ink { fg: look.fg, dim: look.dim };
        let pick: super::model_palette::Pick = std::rc::Rc::new(move |this, value, _, cx| {
            this.close_overlay(cx);
            this.circumvent(chat.clone(), request.clone(), value, cx);
        });
        // (the chat's own model ticked: where it is now, for the eye; any can be picked)
        let palette = self.model_palette("circumvent", &entries, own.as_deref(), ink, pick, cx).max(320.);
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
            Some(palette.into_any_element()),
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
    pub(super) fn press_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.area.overlays.len().checked_sub(1) else {
            return;
        };
        match &self.area.overlays[i] {
            Overlay::SubDialog => frontend_gpui::host_pages::HostPagesOps::sub_press_main(self, window, cx),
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

    /// Enter in an alert none of whose buttons has the focus: its suggested answer, else Cancel, never one that
    /// can't be taken back.
    pub(super) fn press_default(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.overlay_focus.is_focused(window) {
            return;
        }
        if let Some(Overlay::Alert { choices, .. }) = self.area.overlays.last() {
            let answer = choices.iter().find(|c| matches!(c.kind, Response::Suggested)).map_or("cancel", |c| c.id);
            self.alert_answered(self.area.overlays.len() - 1, answer, cx);
        }
    }

    pub(super) fn alert_answered(&mut self, i: usize, answer: &str, cx: &mut Context<Self>) {
        if i >= self.area.overlays.len() {
            return;
        }
        let Overlay::Alert { action, .. } = self.area.overlays.remove(i) else {
            return;
        };
        // (its focus went with it: the chat's box given it back)
        self.focus_box = true;
        cx.notify();
        match (action, answer) {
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

    // ---- Send Feedback

    /// Send Feedback…: frontend_gpui::feedback_ui's dialog (Record's too), a menu open under it shut first.
    pub(super) fn open_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.area.drop = None;
        frontend_gpui::feedback_ui::open(self, window, cx);
    }

    pub(super) fn save_feedback(&mut self, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::save(self, cx);
    }

    /// The Capture bar at the window's foot (render puts it there), while a capture's pending.
    pub(super) fn capture_bar(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        frontend_gpui::feedback_ui::capture_bar(self, look, cx)
    }

    pub(super) fn take_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::take_capture(self, window, cx);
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
            // (code:PATH|LINE|FIND,PATH2|LINE…: files' code in tabs beside the chat (main_tabs.rs), as a link in a reply
            // opens them, the last in front, finding FIND in it)
            "code" => {
                let arg = arg.unwrap_or_default();
                for one in arg.split(',') {
                    let mut parts = one.split('|');
                    let path = parts.next().unwrap_or_default().to_owned();
                    let line = parts.next().and_then(|l| l.parse::<usize>().ok());
                    let find = parts.next().map(str::to_owned).filter(|f| !f.is_empty());
                    if !self.show_code(&path, line, window, cx) {
                        self.toast(format!("{path}: not one to read here"), cx);
                        continue;
                    }
                    if let Some(q) = find
                        && let Some(super::main_tabs::MainTab::Code(c)) = self.main_tabs.tabs.last()
                    {
                        let view = c.view.clone();
                        view.update(cx, |v, cx| v.find_text(&q, window, cx));
                    }
                }
            }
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
                frontend_gpui::host_pages::HostPagesOps::sub_open(self, frontend_gpui::host_pages::SubDialog::AddKind { host: 0 }, cx);
                cx.notify();
            }
            "openrouter" => {
                self.open_settings(Some("subscriptions"), window, cx);
                if let Some(host) = self.hosts_here().into_iter().next() {
                    let (_, on) = self.openrouter_state(&host);
                    self.openrouter_form(&host, on, window, cx);
                }
            }
            // (an update's confirmation, as Update to <version> opens it; checkout: off a checkout's own build;
            // unverified: its checksum couldn't be checked)
            "update-dialog" => {
                let arg = arg.as_deref().unwrap_or("");
                let ready = super::app_update::preview_ready(arg.contains("checkout"), !arg.contains("unverified"));
                self.ask_update(ready, cx)
            }
            "find" => {
                self.find_words(arg.as_deref().unwrap_or_default(), window, cx);
            }
            "inbox" => {
                self.inbox_inputs.scene_host_away = arg.as_deref() == Some("away");
                self.show_inbox(cx);
                if self.scene_still && arg.as_deref() == Some("bots") {
                    self.inbox_inputs.scene_bots = true;
                    self.inbox_inputs.filter_open = Some("inbox-bots");
                    self.view.inbox_bots.insert("Juniper".into());
                    self.list_opened(&client_core::copy::say("inbox.search_bots", &[]), window, cx);
                }
            }
            // (transcript-search[:QUERY]: ⌘⇧F, what's typed searched)
            "transcript-search" => self.open_transcript_search(arg.as_deref().unwrap_or_default(), window, cx),
            // (docker[:<page>[,select|logs|logs:<name>|remove|filter:<n>]]: ☰ → Docker on this machine's host)
            // (kube[:<context>[,<page resource>[,select|logs|delete|owner]]], kube:contexts[:Q]: ☰ → Kubernetes on this machine's host)
            "kube" => self.open_kube(None, Some(super::resources::kube::scene_ask(arg.as_deref())), window, cx),
            "docker" => self.open_docker(None, Some(super::resources::docker::scene_ask(arg.as_deref())), window, cx),
            // (the Inbox's first ask opened on its own page, once its asks are read)
            "inbox-ask" => {
                self.inbox_inputs.open_first = true;
                self.inbox_inputs.open_titled = None;
                // (inbox-ask:history: its thread unfolded; history-whole: its earlier versions whole)
                self.inbox_inputs.history = arg.as_deref().is_some_and(|a| a.starts_with("history"));
                // (inbox-ask:forward: its Forward… opened, its first Bot picked)
                self.inbox_inputs.forward_scene = arg.as_deref() == Some("forward");
                self.inbox_inputs.thread_whole = arg.as_deref() == Some("history-whole");
                // (inbox-ask:attached: a picture and a PDF attached to its box)
                self.inbox_inputs.attach_scene = arg.as_deref() == Some("attached");
                self.show_inbox(cx);
            }
            // (inbox-ask-titled:WORDS: the first ask whose title says them opened on its own page)
            "inbox-ask-titled" => {
                self.inbox_inputs.open_first = true;
                self.inbox_inputs.open_titled = arg.clone();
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
            "mesh" => {
                self.open_mesh(cx);
                // (mesh:waits, a scene's: Update All pressed, every host's restart said to wait)
                if arg.as_deref() == Some("waits") {
                    for key in self.network.read(client_core::restart_status::askable) {
                        frontend_gpui::app_dialogs_ui::update_waits(self, key, &frontend_gpui::app_dialogs_ui::RestartsShown::All, cx);
                    }
                }
            }
            "feedback" => self.open_feedback(window, cx),
            // (☰ → Databases on this machine's host; databases:select, :rows, :find:TEXT once its cards are in)
            "databases" => {
                self.db_scene = arg.clone().filter(|a| a != "sample").map(|a| a.strip_prefix("sample:").map(str::to_owned).unwrap_or(a));
                let sample = arg.as_deref().is_some_and(|a| a == "sample" || a.starts_with("sample:"));
                self.open_databases_on(None, sample, window, cx);
                // (databases:sample: a made-up schema drawn, no server needed)
                if sample {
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
                self.area.feedback.capturing = true;
                cx.notify();
            }
            #[cfg(feature = "snapshot")]
            "menu-neon" => {
                use client_core::{main_menu::UsageRow, subscriptions::{Limit, Read}};
                if let Some(item) = self.view.selected_chat.as_ref() {
                    self.network.scene_neon(item);
                }
                if let Some(target) = frontend_gpui::menu_ui::chat_usage_target(&self.network, self.view.selected_chat.as_ref())
                    && target.provider == "antigravity"
                {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
                    let weekly = if arg.as_deref() == Some("soon") { 7200. } else { 285000. };
                    let limits = [("gemini_5_hour", 31., 7200.), ("gemini_7_day", 62., weekly),
                        ("claude_gpt_5_hour", 47., 9400.), ("claude_gpt_7_day", 76., 418000.)]
                        .into_iter().map(|(key, percent, delay)| Limit {
                            key: key.into(), name: key.into(), percent, resets: Some(now + delay),
                        }).collect();
                    let read = Read::Limits { limits, tracked: None };
                    let row = UsageRow::Shown {
                        name: "Antigravity".into(),
                        lines: client_core::main_menu::usage_lines(&read, None),
                        stale: false, read: None, profile: String::new(),
                    };
                    self.area.menu_usage = Some((target, row, std::time::Instant::now()));
                    self.menu = Some(super::Menu::Main);
                    cx.notify();
                }
            }
            #[cfg(feature = "snapshot")]
            "sidebar-pick" | "sidebar-drop" => self.sidebar_pick_scene(what == "sidebar-drop", window, cx),
            "menu" => {
                self.menu = Some(super::Menu::Main);
                // (menu:ACTION: that view's row's host caret opened too, its host list, e.g. menu:terminal)
                if let Some(name) = arg.as_deref() {
                    self.host_list_opened(window, cx);
                    self.area.drop = Some(format!("family-{name}"));
                }
                cx.notify();
            }
            // (the health menu: what's wrong, each host's line; with --scene health-sample, a sample host health and two
            // notices in Recent)
            "health" => {
                if self.scene_health {
                    self.toast_with(say("sidebar.group_deleted", &[("name", "Errands".into())]), None, 1, cx);
                    self.toast(say("hosts.now_deactivated", &[("host", "studio".into())]), cx);
                }
                self.menu = Some(super::Menu::Health);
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
            // (the left bar's All groups ▾ open: the groups, Group by, New Group…)
            "groups-menu" => {
                self.menu = Some(super::Menu::Groups);
                self.list_opened(&say("sidebar.search_groups", &[]), window, cx);
                cx.notify();
            }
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
                        frontend_gpui::feedback_ui::DRAFT.with(|d| d.borrow_mut().text = sample.to_owned());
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
            // (trash:<id>: Move to Trash asked of a chat of this host's)
            "trash" => self.ask_trash(client_core::state::HostItem { host, id: arg.unwrap_or_default() }, "", cx),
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
            // (toast:WORDS, a scene's: a toast that says them)
            "toast" => self.toast_with(arg.unwrap_or_default(), None, 30, cx),
            "waiting-for" => {
                // (waiting-for:restart, a scene's: this machine's host asked to restart once nothing runs, as ☰ →
                // Restart Daemon does, then held (paused, as the dialog holds it), so the list is what it's waiting
                // for and the host stays up under the shot whatever runs)
                if arg.as_deref() == Some("restart")
                    && let Some(key) = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))
                {
                    let client = self.network.client(&key);
                    self.runtime.spawn(async move {
                        let _ = restart::send_restart(client.clone(), &restart::restart_msg(false)).await;
                        let _ = restart::send_restart(client, &client_core::restart_status::pause_msg()).await;
                    });
                }
                // (waiting-for:NAME, a scene's: another host's)
                let other = arg.as_deref().and_then(|name| {
                    self.network.read(|app| app.hosts.remotes.values().find(|r| r.label() == Some(name)).map(|r| r.key.clone()))
                });
                frontend_gpui::app_dialogs_ui::AppDialogsHost::ad_restart_host(self, other.unwrap_or(host), cx);
            }
            // (Settings → Subscriptions → Add Subscription's account form, its provider's: claude unless given;
            // codex-elsewhere: Codex's, its sign-in going on on another machine, at its page)
            "add-account" => {
                // (over Settings, as it's opened: an answer once Settings is closed is dropped)
                self.open_settings(Some("subscriptions"), window, cx);
                let picked = self.picked_host();
                let provider = arg.unwrap_or_else(|| "claude".into());
                let elsewhere = provider.strip_suffix("-elsewhere").map(str::to_owned);
                let provider = elsewhere.clone().unwrap_or(provider);
                frontend_gpui::host_pages::HostPagesOps::account_form(self, &picked, frontend_gpui::host_pages::FormKind::Add, &provider, None, window, cx);
                if elsewhere.is_some()
                    && let Some(frontend_gpui::host_pages::SubDialog::Account(f)) = self.area.pages.sub_dialog.as_mut()
                {
                    use client_core::wire::types::{ChatLogin, ChatLoginMethod, ChatLoginState};
                    let mut card = client_core::subscriptions::SignInCard::codex(false, false);
                    card.login(&ChatLogin {
                        state: ChatLoginState::SigningIn,
                        method: Some(ChatLoginMethod::Browser),
                        url: Some("https://example.org/sign-in".into()),
                        code: None,
                        port: None,
                        opened: None,
                        expired: None,
                        reason: None,
                        who: None,
                        turn: None,
                    });
                    f.card = Some(card);
                }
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
                        return;
                    }
                }
                baude_children::leave(child);
            })
            .detach();
        }
    }
}

/// A window's place as a restart keeps it: its size and top-left (the main screen's top-left, y down: gpui's window
/// points), and whether it's maximized or full screen (BaudeInternal#708).
type Kept = Option<((i32, i32), (i32, i32), bool)>;

fn kept(window: &Window) -> Kept {
    // (full screen: the bounds it comes out to; zoomed, as gpui 0.3's macOS window says only by is_maximized (its
    // window_bounds is Windowed then): its zoomed bounds, the size it had before not told)
    let (b, maximized) = match window.window_bounds() {
        gpui::WindowBounds::Fullscreen(b) | gpui::WindowBounds::Maximized(b) => (b, true),
        gpui::WindowBounds::Windowed(b) => (b, window.is_maximized()),
    };
    let n = |p: gpui::Pixels| f32::from(p) as i32;
    Some(((n(b.size.width), n(b.size.height)), (n(b.origin.x), n(b.origin.y)), maximized))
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
    super::app_update::hold(state.as_ref().and_then(|s| s.held_update));
    RESTORED.with_borrow_mut(|r| *r = state);
    (first, others)
}

/// The messages it was still to be answered for, and those left as the app last quit: the first window's to send again.
pub(super) fn take_unanswered() -> Vec<restart::Unanswered> {
    static TAKEN: std::sync::Once = std::sync::Once::new();
    let mut sent = Vec::new();
    TAKEN.call_once(|| sent = client_core::unsent::take());
    RESTORED.with_borrow_mut(|state| sent.extend(state.as_mut().map(|s| std::mem::take(&mut s.unanswered)).unwrap_or_default()));
    sent
}

/// Only one window should replay a pending edit to the host.
pub(super) fn take_pending(chat: &client_core::state::HostItem) -> Option<(i64, String)> {
    RESTORED.with_borrow_mut(|state| {
        let pending = &mut state.as_mut()?.pending;
        let at = pending.iter().position(|(item, _, _)| item == chat)?;
        let (_, epoch, base) = pending.swap_remove(at);
        Some((epoch, base))
    })
}

/// Send Feedback in Baude's window: its state in the area, shown as its overlays, the open chat's context and transcript
/// with the note, its toasts, and dictation in the note's corner.
impl frontend_gpui::feedback_ui::FeedbackHost for Shell {
    fn feedback(&mut self) -> &mut frontend_gpui::feedback_ui::FeedbackState {
        &mut self.area.feedback
    }

    fn feedback_ref(&self) -> &frontend_gpui::feedback_ui::FeedbackState {
        &self.area.feedback
    }

    fn feedback_show(&mut self, shown: Option<frontend_gpui::feedback_ui::Shown>, cx: &mut Context<Self>) {
        use frontend_gpui::feedback_ui::Shown;
        // (the note shut: dictation into it let go of)
        if shown != Some(Shown::Note)
            && let Some(note) = self.area.feedback.note.clone()
        {
            self.stop_draft(&note);
        }
        self.area.overlays.retain(|o| !matches!(o, Overlay::Feedback | Overlay::MarkRegions));
        match shown {
            Some(Shown::Note) => self.area.overlays.push(Overlay::Feedback),
            Some(Shown::Marks) => self.area.overlays.push(Overlay::MarkRegions),
            None => {}
        }
        cx.notify();
    }

    fn feedback_offers_transcript(&self) -> bool {
        self.view.selected_chat.is_some()
    }

    fn feedback_context(&self, send_transcript: bool, _cx: &mut Context<Self>) -> Vec<String> {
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
            context.push(format!("- session: {} ({})", item.id, title.unwrap_or_default()));
        }
        context.push(say("report.folder_line", &[("folder", self.cwd.clone().unwrap_or_default().into())]));
        context.push(format!(
            "- app: {}",
            std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
        ));
        if send_transcript && let Some(text) = self.report_job(feedback::REPORT_MOST).and_then(|make| make()) {
            context.extend(feedback::report_lines(&[(say("report.the_chat", &[]), text)]));
        }
        context
    }

    fn feedback_toast(
        &mut self,
        said: String,
        link: Option<(String, frontend_gpui::feedback_ui::Link)>,
        secs: u64,
        cx: &mut Context<Self>,
    ) {
        use frontend_gpui::feedback_ui::Link;
        let button = link.map(|(label, to)| {
            (
                label,
                match to {
                    Link::Folder(folder) => ToastAction::OpenFolder(folder),
                    Link::Url(url) => ToastAction::OpenUrl(url),
                },
            )
        });
        self.toast_with(said, button, secs, cx);
    }

    fn feedback_note_action(
        &mut self,
        note: &gpui::Entity<gpui_kit::input::InputState>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        Some(self.draft_action(note, |this, _, cx| this.save_feedback(cx), cx).row(cx).into_any_element())
    }
}

/// Baude's window as ☰'s app dialogs' host (frontend_gpui::app_dialogs_ui): its toasts, its overlays for a rename,
/// a removal and what a restart waits for.
impl frontend_gpui::app_dialogs_ui::AppDialogsHost for Shell {
    fn ad_toast(&mut self, said: String, waiting: Option<String>, secs: u64, cx: &mut Context<Self>) {
        let button = waiting.map(|k| (say("hosts.restart_details", &[]), ToastAction::WaitingFor(k)));
        self.toast_with(said, button, secs, cx);
    }
    fn ad_open_changelog(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        self.open_changelog(commit, cx);
    }
    fn ad_rename_host(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        let (alias, own) = self.network.read(|app| {
            let r = app.hosts.remotes.get(&key);
            (r.and_then(|r| r.alias.clone()).unwrap_or_default(), r.and_then(|r| r.info.as_ref()?.name.clone()).unwrap_or_default())
        });
        // (left empty, its own name again)
        let entry = self.rename_entry(&own, &alias, window, cx);
        self.area.overlays.push(Overlay::MeshRename { key, entry });
        cx.notify();
    }
    fn ad_remove_host(&mut self, key: String, label: String, _window: &mut Window, cx: &mut Context<Self>) {
        self.area.overlays.push(Overlay::Alert {
            id: "mesh-remove",
            heading: say("mesh_versions.remove_heading", &[("host", label.into())]),
            body: Some(say("mesh_versions.remove_body", &[])),
            choices: vec![
                Choice { id: "cancel", label: say("common.cancel", &[]), kind: Response::Plain },
                Choice { id: "remove", label: say("common.remove", &[]), kind: Response::Destructive },
            ],
            action: AlertAction::RemoveHost { key },
        });
        cx.notify();
    }
    fn ad_restart_host(&mut self, key: String, cx: &mut Context<Self>) {
        // (its toast's pause is the dialog's now)
        let shown = client_core::restart_status::Shown::new(&self.network, &key);
        self.ad_unpause(&key);
        self.area.overlays.push(Overlay::Restart(shown));
        frontend_gpui::app_dialogs_ui::watch_restarts(self, cx);
        cx.notify();
    }
    fn ad_restart_close(&mut self, cx: &mut Context<Self>) {
        self.close_overlay(cx);
        frontend_gpui::app_dialogs_ui::watch_restarts(self, cx);
    }
    fn ad_restarts(&mut self) -> &mut frontend_gpui::app_dialogs_ui::Restarts {
        &mut self.area.restarts
    }
    fn ad_restarts_shown(&self) -> frontend_gpui::app_dialogs_ui::RestartsShown {
        use frontend_gpui::app_dialogs_ui::RestartsShown;
        // (the topmost of them: a restart dialog over Mesh is the one looked at)
        let shown = self.area.overlays.iter().rev().find_map(|o| match o {
            Overlay::Mesh => Some(RestartsShown::All),
            Overlay::Restart(shown) => Some(RestartsShown::Of(shown.key().to_owned())),
            _ => None,
        });
        shown.unwrap_or(RestartsShown::None)
    }
    fn ad_unpause(&mut self, key: &str) {
        self.area.toasts.retain(|t| t.pausing.as_ref().is_none_or(|p| p.key() != key));
    }
    fn ad_sees_chats(&self) -> bool {
        true
    }
    fn ad_bot_picture(&self, bot: &client_core::state::HostItem, stamp: &str) -> Option<Arc<gpui::RenderImage>> {
        self.bot_pictures.get(&(bot.host.clone(), bot.id.clone(), stamp.to_owned())).cloned()
    }
    fn ad_see_chat(&mut self, chat: client_core::state::HostItem, window: &mut Window, cx: &mut Context<Self>) {
        // (the restart paused still while the chat's looked at, as the toast says)
        let shown = self.area.overlays.drain(..).filter_map(|o| match o {
            Overlay::Restart(shown) => Some(shown),
            _ => None,
        });
        if let Some(shown) = shown.last().filter(|s| s.pausing()) {
            let button = Some((say("hosts.restart_details", &[]), ToastAction::WaitingFor(shown.key().to_owned())));
            let said = frontend_gpui::app_dialogs_ui::on_host(self, shown.key(), client_core::restart_status::waits(true, 0));
            self.area.toasts.push(super::area::Toast { text: said, at: std::time::Instant::now(), secs: 0, button, pausing: Some(shown) });
            self.keep_paused(cx);
        }
        self.open_chat(chat, window, cx);
    }
}
