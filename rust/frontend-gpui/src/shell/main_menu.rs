//! Baude's ☰ in GPUI, from client-core's main_menu: its sections, check items ticked, keys beside their items, the
//! views over the window as splits (name: the active host; caret: another), the chat's subscription's usage row; and
//! the keys (Ctrl+, / ⌘, Settings, Ctrl+. / ⌘. Send Feedback, Ctrl+Shift+Enter Maximise).

use client_core::{
    copy::say,
    main_menu::{self, Action, Section, UsageRow, UsageTarget},
    prefs::GeneralSettings,
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, KeyBinding, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, actions, div, prelude::FluentBuilder, px,
};
use serde_json::json;

use super::{
    Shell,
    prefs_kit::{self as kit, Look},
};

actions!(
    baude,
    [
        OpenSettings,
        SendFeedback,
        Maximise,
        DialogTab,
        DialogTabBack
    ]
);

/// The keys ☰'s items take.
pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        KeyBinding::new("secondary-,", OpenSettings, None),
        KeyBinding::new("secondary-.", SendFeedback, None),
        KeyBinding::new("ctrl-shift-enter", Maximise, None),
        // (over gpui-component's Root, whose Tab walks the whole window: an open dialog keeps Tab to itself)
        KeyBinding::new("tab", DialogTab, Some("BaudeShell")),
        KeyBinding::new("shift-tab", DialogTabBack, Some("BaudeShell")),
    ]);
}

/// A key as ☰ shows it beside its item.
fn accel_said(accel: &str) -> String {
    let mac = cfg!(target_os = "macos");
    accel
        .replace("<Primary>", if mac { "⌘" } else { "Ctrl+" })
        .replace("<Control>", if mac { "⌃" } else { "Ctrl+" })
        .replace("<Shift>", if mac { "⇧" } else { "Shift+" })
        .replace("comma", ",")
        .replace("period", ".")
        .replace("Return", if mac { "↩" } else { "Enter" })
}

impl Shell {
    pub(super) fn on_open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(None, window, cx);
    }

    pub(super) fn on_send_feedback(
        &mut self,
        _: &SendFeedback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.capture_pending {
            self.take_capture(cx);
        } else {
            self.open_feedback(window, cx);
        }
    }

    pub(super) fn on_maximise(&mut self, _: &Maximise, _: &mut Window, cx: &mut Context<Self>) {
        self.maximise(cx);
    }

    /// Maximise the Chat: both bars slid away, and back to exactly what was shown.
    fn maximise(&mut self, cx: &mut Context<Self>) {
        match self.area.maximised.take() {
            Some((s, p)) => {
                self.sidebar = s;
                self.view.side_panel_open = p;
            }
            None => {
                self.area.maximised = Some((self.sidebar, self.view.side_panel_open));
                self.sidebar = false;
                self.view.side_panel_open = false;
            }
        }
        cx.notify();
    }

    /// ☰'s rows.
    pub(super) fn main_menu_entries(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = Look::of(cx);
        let mut out: Vec<AnyElement> = vec![];
        let (read_only, archived) = self.read_only();
        for (si, section) in main_menu::sections().into_iter().enumerate() {
            let mut part: Vec<AnyElement> = vec![];
            match section {
                Section::Items(items) => {
                    for action in items {
                        if action.family() {
                            part.push(self.family_row(action, look, cx));
                            continue;
                        }
                        let checked = match action {
                            Action::ReadOnly => Some(read_only),
                            Action::FullWidth => Some(self.area.settings.flag("full_width")),
                            Action::CodeWrap => Some(self.area.settings.flag("code_wrap")),
                            _ => None,
                        };
                        let enabled = !(action == Action::ReadOnly && archived);
                        let accel = action.accel().map(accel_said);
                        let row = kit::row()
                            .id(SharedString::from(format!("main-{}", action.name())))
                            .w_full()
                            .gap(px(8.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .when(enabled, |r| {
                                r.cursor_pointer().hover(|s| s.bg(look.fg.opacity(0.08)))
                            })
                            .when(!enabled, |r| r.opacity(0.5))
                            // (a check item's tick in the gutter at its start, as GTK's menus have it)
                            .child(div().w(px(16.)).when_some(checked, |d, on| {
                                d.child(
                                    kit::icon("adwaita/object-select-symbolic.svg", 16.)
                                        .text_color(look.fg)
                                        .when(!on, |i| i.opacity(0.)),
                                )
                            }))
                            .child(div().flex_1().child(action.label()))
                            .children(accel.map(|a| kit::dim(a, look)))
                            .when(enabled, |r| {
                                r.on_click(cx.listener(move |this, _, window, cx| {
                                    this.menu = None;
                                    this.main_action(action, window, cx);
                                }))
                            });
                        part.push(row.into_any_element());
                    }
                }
                Section::Usage => {
                    if let Some(row) = self.usage_row(look, window, cx) {
                        part.push(row);
                    }
                }
            }
            if part.is_empty() {
                continue;
            }
            if si > 0 && !out.is_empty() {
                out.push(
                    div()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(look.border)
                        .into_any_element(),
                );
            }
            out.extend(part);
        }
        out
    }

    fn main_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Record => self.open_record(cx),
            Action::CopyTranscript => self.copy_transcript(cx),
            Action::ReadOnly => self.toggle_read_only(cx),
            Action::Maximise => self.maximise(cx),
            Action::FullWidth | Action::CodeWrap => {
                let key = if action == Action::FullWidth {
                    "full_width"
                } else {
                    "code_wrap"
                };
                let on = self.area.settings.flag(key);
                self.save_setting(key, json!(!on));
            }
            Action::Settings => self.open_settings(None, window, cx),
            Action::Changelog => self.open_changelog(None, cx),
            Action::Mesh => self.open_mesh(cx),
            Action::Feedback => self.open_feedback(window, cx),
            Action::OngoingFeedback => self.toast(action.label(), cx),
            Action::Restart => self.restart_app(window, cx),
            Action::RestartDaemon => self.restart_daemon(cx),
            Action::Quit => self.quit_all(false, cx),
            family => self.open_view(family, None, window, cx),
        }
        cx.notify();
    }

    /// A view over the window opened on a host (None: the active one). The pages that own them hook in here.
    pub(super) fn open_view(
        &mut self,
        action: Action,
        host: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = window;
        let here = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        });
        // (☰ → Browser on this machine: Emission's window brought to the front, else started: menufamily.open_browser)
        if client_core::main_menu::browser_here(action, host.as_deref(), here.as_deref())
            && let Some(here) = here
        {
            self.ask_host(
                &here,
                client_core::host_ask::browser_open_msg(),
                cx,
                |this, reply, cx| {
                    if let Some(e) = client_core::host_ask::failed(&reply) {
                        let e = e.to_owned();
                        this.toast(e, cx);
                    }
                },
            );
            return;
        }
        let which = match action {
            Action::Kubernetes => Some(super::views::Which::Kube),
            Action::Docker => Some(super::views::Which::Docker),
            Action::Databases => Some(super::views::Which::Databases),
            _ => None,
        };
        match which {
            Some(which) => self.open_view_on(which, host, cx),
            None => self.toast(action.label(), cx),
        }
    }

    /// A view's split row: its name (opens on the active host), and a caret listing the hosts.
    fn family_row(&mut self, action: Action, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let id = format!("family-{}", action.name());
        let open = self.area.drop.as_deref() == Some(id.as_str());
        let open_id: String = id.clone();
        let name = div()
            .id(SharedString::from(format!("{id}-name")))
            .flex_1()
            .pl(px(32.))
            .pr(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(look.fg.opacity(0.08)))
            .child(action.label())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.menu = None;
                this.open_view(action, None, window, cx);
            }));
        let caret = div()
            .id(SharedString::from(format!("{id}-caret")))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(look.fg.opacity(0.08)))
            .child(kit::icon("adwaita/pan-down-symbolic.svg", 14.).text_color(look.fg))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.area.drop = if this.area.drop.as_ref() == Some(&open_id) {
                    None
                } else {
                    Some(open_id.clone())
                };
                cx.notify();
            }));
        let list = open.then(|| {
            let rows: Vec<AnyElement> = self
                .hosts_here()
                .into_iter()
                .map(|h| {
                    let key = h.remote.clone();
                    kit::option_row(
                        SharedString::from(format!("{id}-{}", h.key)),
                        h.name.clone(),
                        Some(
                            kit::icon(kit::icon_path(h.icon()), 16.)
                                .text_color(look.fg)
                                .into_any_element(),
                        ),
                        false,
                        look,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        this.area.drop = None;
                        this.open_view(action, Some(key.clone()), window, cx);
                    }))
                    .into_any_element()
                })
                .collect();
            gpui::deferred(gpui::anchored().child(kit::drop_list(rows, look, 200.)))
                .with_priority(3)
        });
        kit::row()
            .w_full()
            .child(name)
            .child(div().relative().child(caret).children(list))
            .into_any_element()
    }

    /// Whose usage ☰'s row shows: the open chat's subscription, else Claude's on this machine's host.
    fn usage_target(&self) -> Option<UsageTarget> {
        if let Some(item) = self.view.selected_chat.clone()
            && let Some(found) = self.network.read(|app| {
                let s = app
                    .hosts
                    .remotes
                    .get(&item.host)?
                    .chats
                    .iter()
                    .find(|c| c.id == item.id)?;
                let v = serde_json::to_value(s).ok()?;
                let model = v["model"].as_str().unwrap_or_default().to_owned();
                Some(UsageTarget {
                    host: item.host.clone(),
                    provider: match client_core::models::program(&model) {
                        "codex" => "codex",
                        "antigravity" => "antigravity",
                        _ => "claude",
                    }
                    .into(),
                    account: v["account"].as_str().map(str::to_owned),
                })
            })
        {
            return Some(found);
        }
        let host = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine())
                .map(|r| r.key.clone())
        })?;
        Some(UsageTarget {
            host,
            provider: "claude".into(),
            account: None,
        })
    }

    fn usage_row(
        &mut self,
        look: Look,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = self.usage_target()?;
        let stale = self.area.menu_usage.as_ref().is_none_or(|(t, _, at)| {
            *t != target || at.elapsed().as_secs() >= client_core::subscriptions::USAGE_S
        });
        if stale {
            let keep = self
                .area
                .menu_usage
                .as_ref()
                .filter(|(t, ..)| *t == target)
                .map(|(_, r, _)| r.clone())
                .unwrap_or(UsageRow::Placeholder);
            self.area.menu_usage = Some((target.clone(), keep, std::time::Instant::now()));
            let t = target.clone();
            self.ask_host(
                &target.host,
                client_core::subscriptions::list_msg(),
                cx,
                move |this, reply, cx| {
                    let row = main_menu::listed(&t, &reply);
                    let read = if let UsageRow::Shown { read: Some(r), .. } = &row {
                        Some(r.clone())
                    } else {
                        None
                    };
                    this.area.menu_usage = Some((t.clone(), row, std::time::Instant::now()));
                    if let Some(read) = read {
                        let t2 = t.clone();
                        this.ask_host(&t.host, read, cx, move |this, reply, _| {
                            if let Some((tt, UsageRow::Shown { lines, stale, .. }, _)) =
                                this.area.menu_usage.as_mut()
                                && *tt == t2
                            {
                                *lines = main_menu::read(&reply);
                                *stale = false;
                            }
                        });
                    }
                },
            );
        }
        let (name, lines, stale) = match self.area.menu_usage.as_ref().map(|(_, r, _)| r.clone()) {
            Some(UsageRow::None) => return None,
            Some(UsageRow::Shown {
                name, lines, stale, ..
            }) => (name, lines, stale),
            _ => (
                say("subscriptions.checking", &[]),
                client_core::subscriptions::Lines::Bars {
                    groups: vec![],
                    notes: vec![],
                },
                true,
            ),
        };
        let row = kit::column()
            .id("main-usage")
            .w(px(main_menu::min_width() as f32))
            .gap(px(6.))
            .pl(px(32.))
            .pr(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(look.fg.opacity(0.08)))
            .when(!name.is_empty(), |c| c.child(kit::heading(name)))
            .child(
                div()
                    .when(stale, |d| {
                        d.opacity(client_core::subscriptions::stale_opacity() as f32)
                    })
                    .child(super::host_pages::limit_grid(&lines, 1, look)),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.menu = None;
                this.open_settings(Some("subscriptions"), window, cx);
            }));
        Some(row.into_any_element())
    }

    /// The width ☰ opens at.
    pub(super) fn main_menu_width() -> f32 {
        (main_menu::min_width() as f32 + 16.).max(260.)
    }
}
