use std::{collections::BTreeSet, rc::Rc, sync::Arc};

use client_core::{
    desktop::{self, ChatBlock, ChatSetting},
    wire::types::{InboxAskStatus, SessionState},
};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Corners, Div, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, RenderImage, SharedString, StatefulInteractiveElement, Styled, Window,
    canvas, div, list, point, px, size, svg, prelude::FluentBuilder,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, StyledExt, ThemeMode,
    button::{Button, ButtonVariants}, input::Input, text::TextView,
};
use image::{Frame, ImageReader, RgbaImage};

use super::{Menu, Page, Panel, Shell};

const PANELS: &[(Panel, &str, &str)] = &[
    (Panel::Subagents, "Subagents", "baude/baude-meta-symbolic.svg"),
    (Panel::Processes, "Processes", "adwaita/utilities-terminal-symbolic.svg"),
    (Panel::Artifacts, "Artifacts", "adwaita/x-office-document-symbolic.svg"),
    (Panel::Git, "Git", "adwaita/view-list-symbolic.svg"),
    (Panel::Files, "Files", "adwaita/folder-symbolic.svg"),
];

fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

fn row() -> Div {
    div().flex().items_center().min_w_0()
}

fn icon(path: &'static str) -> impl IntoElement {
    svg().path(path).size(px(16.)).flex_shrink_0()
}

fn button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).label(label).ghost().small()
}

fn icon_button(id: &'static str, label: &'static str, path: &'static str) -> Button {
    Button::new(id).ghost().small().child(icon(path)).tooltip(label)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let sidebar = self.sidebar.then(|| self.sidebar(cx));
        let header = self.header(cx);
        let body = match self.page {
            Page::Chat => self.chat(window, cx),
            Page::Inbox => self.inbox(cx),
            Page::Meta => page("Meta", cx).child(self.host_details(cx)),
            Page::Shared => page("Shared", cx),
        };
        let menu = self.menu.map(|menu| self.menu(menu, cx));
        column().relative().size_full()
            .bg(theme.background).text_color(theme.foreground)
            .font_family(theme.font_family.clone()).text_size(px(14.))
            .child(header)
            .child(div().flex().flex_1().min_h_0().children(sidebar).child(body))
            .children(menu)
    }
}

impl Shell {
    fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(menu) { None } else { Some(menu) };
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let title = self.current().map(desktop::chat_title).unwrap_or("Baude").to_owned();
        let model_value = self.current().and_then(|chat| chat.model.clone().flatten())
            .or_else(|| if self.current().is_none() { self.draft_options.model.clone() } else { None });
        let (default, models) = self.models();
        let model_value = model_value.or(default);
        let selected = models.iter().find(|model| model_value.as_deref().is_some_and(|value| model.value.eq_ignore_ascii_case(value)));
        let name = selected.map(|model| model.label.as_str()).or(model_value.as_deref()).unwrap_or("Model");
        let effort = self.current().and_then(|chat| chat.effort.as_ref().and_then(|value| value.as_deref()))
            .or_else(|| self.draft_options.effort.as_deref().filter(|_| self.current().is_none()))
            .or_else(|| selected.and_then(|model| model.default_effort.as_deref()));
        let mode = self.current().and_then(|chat| chat.mode.as_ref().and_then(|value| value.as_deref()))
            .or(self.draft_options.mode.as_deref()).unwrap_or_else(|| {
                if desktop::permission_modes(model_value.as_deref()).len() == 3 { "default" } else { "auto" }
            });
        let mode_label = desktop::permission_modes(model_value.as_deref()).iter()
            .find(|(value, _)| value == &mode).map(|(_, label)| *label).unwrap_or("Mode");
        let fast = self.current().map(|chat| chat.fast == Some(true)).unwrap_or(self.draft_options.fast);
        let unhealthy = self.link_error.is_some() || self.state.hosts.values()
            .any(|host| host.info.as_ref().and_then(|info| info.health.as_ref()).is_some_and(|health| {
                serde_json::to_value(health).ok().is_some_and(|health| health["items"].as_array().is_some_and(|issues| !issues.is_empty()))
            }));
        row().h(px(46.)).px_2().gap_1().border_b_1().border_color(theme.border)
            .child(icon_button("sidebar-toggle", "Show sidebar", "adwaita/view-list-symbolic.svg")
                .on_click(cx.listener(|this, _, _, cx| { this.sidebar = !this.sidebar; cx.notify(); })))
            .child(Button::new("health-light").ghost().small().tooltip("Host health")
                .child(div().text_color(if unhealthy { theme.warning } else { theme.muted_foreground })
                    .child(icon(if unhealthy { "baude/baude-no-connection-symbolic.svg" } else { "baude/baude-dot-symbolic.svg" })))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Health, cx))))
            .child(div().flex_1().min_w_0().px_2().font_semibold().truncate().child(title))
            .child(button("model", format!("{}  ▾", name.chars().take(30).collect::<String>()))
                .child(icon("baude/baude-claude-symbolic.svg"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_menu(Menu::Model, cx);
                    if this.menu == Some(Menu::Model) {
                        this.model_search.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
                    }
                })))
            .child(button("effort", effort.map(desktop::effort_label).unwrap_or("Effort").to_owned())
                .disabled(selected.is_none_or(|model| model.efforts.is_empty()))
                .tooltip("Thinking effort")
                .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Effort, cx))))
            .child(button("mode", format!("{mode_label}  ▾")).tooltip("Permission mode")
                .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Mode, cx))))
            .when(selected.is_some_and(|model| model.fast), |header| {
                header.child(Button::new("fast").small().ghost()
                    .tooltip("Fast mode").child(div().text_color(if fast { theme.warning } else { theme.foreground }).child(icon("baude/baude-fast-symbolic.svg")))
                    .on_click(cx.listener(move |this, _, window, cx| this.setting(ChatSetting::Fast(!fast), window, cx))))
            })
            .child(icon_button("panel-toggle", "Show side panel", "adwaita/sidebar-show-right-symbolic.svg")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.view.side_panel_open = !this.view.side_panel_open;
                    cx.notify();
                })))
            .child(button("appearance", "☰").tooltip("Appearance")
                .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Appearance, cx))))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let host = self.host_for_new().and_then(|host| self.state.hosts.get(&host))
            .and_then(|host| host.info.as_ref()).and_then(|info| info.name.as_deref()).unwrap_or("This machine");
        let waiting = self.state.hosts.values().flat_map(|host| &host.inbox)
            .filter(|ask| ask.status == InboxAskStatus::Waiting).count();
        let inbox = if waiting == 0 { "Inbox".to_owned() } else { format!("Inbox  {waiting}") };
        let mut rows = column().id("session-list").flex_1().overflow_y_scroll().px_2().pb_2().gap_px();
        for group in desktop::sidebar_groups(&self.state, &self.view) {
            let folded = self.view.folded_groups.contains(&group.key);
            let name = if self.state.hosts.len() > 1 { format!("{} · {}", group.name, group.host) } else { group.name.to_owned() };
            let key = group.key;
            let info = row().gap_2()
                .child(if folded { "›" } else { "⌄" })
                .child(icon(if group.bots { "baude/baude-meta-symbolic.svg" } else { "adwaita/folder-symbolic.svg" }))
                .child(div().min_w_0().truncate().child(name));
            rows = rows.child(button(SharedString::from(key.clone()), "").w_full().justify_start().child(info)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.view.folded_groups.remove(&key) { this.view.folded_groups.insert(key.clone()); }
                    cx.notify();
                })));
            if folded { continue; }
            for (chat, session) in group.chats {
                let active = self.page == Page::Chat && self.view.selected_chat.as_ref() == Some(&chat);
                let color = match session.state {
                    Some(SessionState::Working) => theme.primary,
                    Some(SessionState::Waiting) => theme.warning,
                    Some(SessionState::Idle) => theme.success,
                    _ => theme.muted_foreground.opacity(0.55),
                };
                let title = desktop::chat_title(session).to_owned();
                rows = rows.child(row().id(SharedString::from(format!("{}:{}", chat.host, chat.id)))
                    .h(px(31.)).px_3().gap_2().rounded_md().cursor_pointer()
                    .hover(|style| style.bg(theme.list_hover))
                    .when(active, |row| row.bg(theme.accent).text_color(theme.accent_foreground))
                    .child(div().size(px(6.)).rounded_full().bg(color).flex_shrink_0())
                    .child(div().min_w_0().truncate().child(title))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_chat(chat.clone(), window, cx))));
            }
        }
        let navigation = column().p_2().gap_1()
            .child(row().gap_1()
                .child(button("new", "New session").flex_1().justify_start()
                    .child(icon("adwaita/document-new-symbolic.svg")).disabled(!self.connected() || self.pending)
                    .on_click(cx.listener(|this, _, window, cx| this.start(None, None, window, cx))))
                .child(button("new-host", host.to_owned()).tooltip("New session host")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Host, cx)))))
            .child(button("folder", "Open folder").justify_start().child(icon("adwaita/folder-open-symbolic.svg"))
                .disabled(!self.connected() || self.pending).on_click(cx.listener(|this, _, window, cx| this.folder_dialog(window, cx))))
            .child(self.page_button("inbox", inbox, Page::Inbox, "adwaita/mail-unread-symbolic.svg", cx))
            .child(self.page_button("meta", "Meta".into(), Page::Meta, "baude/baude-meta-symbolic.svg", cx))
            .child(self.page_button("shared", "Shared".into(), Page::Shared, "adwaita/x-office-document-symbolic.svg", cx))
            .child(div().mt_2().child(Input::new(&self.search).small().prefix(icon("adwaita/system-search-symbolic.svg"))))
            .child(row().gap_1()
                .child(button("hosts", filter_label("Hosts", self.view.sidebar_hosts.len())).on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Hosts, cx))))
                .child(button("groups", filter_label("Groups", self.view.sidebar_groups.len())).on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Groups, cx)))));
        column().w(px(250.)).flex_shrink_0().border_r_1().border_color(theme.sidebar_border).bg(theme.sidebar)
            .child(navigation).child(rows)
    }

    fn page_button(&self, id: &'static str, label: String, page: Page, path: &'static str, cx: &mut Context<Self>) -> Button {
        button(id, label).justify_start().child(icon(path))
            .when(self.page == page, |button| button.outline())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.page = page;
                this.menu = None;
                cx.notify();
            }))
    }

    fn models(&self) -> (Option<String>, Vec<desktop::ModelChoice>) {
        let preferred = self.view.selected_chat.as_ref().map(|chat| chat.host.as_str())
            .or(self.new_host.as_deref()).or(self.local.as_deref());
        desktop::model_choices(&self.state, preferred)
    }

    fn menu(&self, menu: Menu, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let mut entries = column().id("menu-entries").gap_px().max_h(px(420.)).overflow_y_scroll();
        match menu {
            Menu::Health => entries = entries.child(self.host_details(cx)),
            Menu::Appearance => {
                let theme_name = self.package.name.clone();
                entries = entries.child(div().px_2().py_1().text_sm().text_color(theme.muted_foreground).child(theme_name));
                for (mode, label) in [(ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")] {
                    entries = entries.child(menu_button(label, label, mode == theme.mode).on_click(cx.listener(
                        move |this, _, window, cx| {
                            gpui_component::Theme::change(mode, Some(window), cx);
                            this.menu = None;
                            cx.notify();
                        },
                    )));
                }
                entries = entries.child(menu_button("load-theme", "Load theme…", false)
                    .on_click(cx.listener(|this, _, window, cx| this.load_theme(window, cx))));
                entries = entries.child(menu_button("default-theme", "Default theme", false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Ok(theme) = baude_theme::Theme::from_files("Default", None, None) {
                            this.set_theme(theme, window, cx);
                        }
                        this.menu = None;
                        cx.notify();
                    })));
            }
            Menu::Host | Menu::Hosts | Menu::Groups => {
                let choices: Vec<_> = if menu == Menu::Groups {
                    self.state.hosts.values().filter_map(|host| host.info.as_ref())
                        .flat_map(|info| info.groups.iter().flatten().chain(&info.group)).cloned()
                        .collect::<BTreeSet<_>>().into_iter().map(|group| (group.clone(), group)).collect()
                } else {
                    self.state.hosts.iter().map(|(id, host)| {
                        (id.clone(), host.info.as_ref().and_then(|info| info.name.clone()).unwrap_or_else(|| id.clone()))
                    }).collect()
                };
                for (key, label) in choices {
                    let picked = match menu {
                        Menu::Host => self.host_for_new().as_ref() == Some(&key),
                        Menu::Hosts => self.view.sidebar_hosts.contains(&key),
                        _ => self.view.sidebar_groups.contains(&key),
                    };
                    entries = entries.child(menu_button(SharedString::from(key.clone()), label, picked)
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            let modifiers = event.modifiers();
                            let additive = modifiers.shift || modifiers.platform || modifiers.control;
                            match menu {
                                Menu::Host => { this.new_host = Some(key.clone()); this.menu = None; }
                                Menu::Hosts => desktop::pick_filter(&mut this.view.sidebar_hosts, key.clone(), additive),
                                _ => desktop::pick_filter(&mut this.view.sidebar_groups, key.clone(), additive),
                            }
                            if !additive { this.menu = None; }
                            cx.notify();
                        })));
                }
            }
            Menu::Model | Menu::Mode | Menu::Effort => {
                let (default, models) = self.models();
                let picked_model = self.current().and_then(|chat| chat.model.clone().flatten())
                    .or_else(|| self.draft_options.model.clone().filter(|_| self.current().is_none())).or(default);
                let mut options = Vec::new();
                match menu {
                    Menu::Model => {
                        entries = entries.child(Input::new(&self.model_search).small());
                        let query = self.model_search.read(cx).value().to_lowercase();
                        for model in models.iter().filter(|model| model.label.to_lowercase().contains(&query) || model.value.to_lowercase().contains(&query)) {
                            let picked = picked_model.as_deref().is_some_and(|value| model.value.eq_ignore_ascii_case(value));
                            options.push((model.value.clone(), model.label.clone(), picked, ChatSetting::Model(model.value.clone())));
                        }
                        if options.is_empty() { entries = entries.child(div().p_2().text_color(theme.muted_foreground).child("No models match")); }
                    }
                    Menu::Effort => {
                        if let Some(model) = models.iter().find(|model| picked_model.as_deref() == Some(model.value.as_str())) {
                            let effort = self.current().and_then(|chat| chat.effort.clone().flatten())
                                .or(self.draft_options.effort.clone()).or(model.default_effort.clone());
                            for level in &model.efforts {
                                options.push((level.clone(), desktop::effort_label(level).to_owned(), effort.as_ref() == Some(level), ChatSetting::Effort(level.clone())));
                            }
                        }
                    }
                    _ => {
                        let mode = self.current().and_then(|chat| chat.mode.clone().flatten()).or(self.draft_options.mode.clone());
                        options.extend(desktop::permission_modes(picked_model.as_deref()).iter().map(|(value, label)|
                            (value.to_string(), label.to_string(), mode.as_deref() == Some(*value), ChatSetting::Mode(value.to_string()))));
                    }
                }
                for (id, label, picked, setting) in options {
                    entries = entries.child(menu_button(SharedString::from(id), label, picked)
                        .on_click(cx.listener(move |this, _, window, cx| this.setting(setting.clone(), window, cx))));
                }
            }
        }
        let (top, left, right, width) = match menu {
            Menu::Health => (44., Some(42.), None, 310.),
            Menu::Appearance => (44., None, Some(8.), 210.),
            Menu::Model => (44., None, Some(176.), 290.),
            Menu::Effort => (44., None, Some(110.), 200.),
            Menu::Mode => (44., None, Some(75.), 215.),
            Menu::Host => (79., Some(48.), None, 194.),
            Menu::Hosts => (255., Some(8.), None, 224.),
            Menu::Groups => (255., Some(65.), None, 224.),
        };
        div().absolute().inset_0()
            .child(div().absolute().inset_0().id("dismiss-menu").on_click(cx.listener(|this, _, _, cx| { this.menu = None; cx.notify(); })))
            .child(column().absolute().top(px(top)).w(px(width))
                .when_some(left, |el, x| el.left(px(x))).when_some(right, |el, x| el.right(px(x)))
                .p_1().rounded_lg().border_1().border_color(theme.border).bg(theme.popover)
                .text_color(theme.popover_foreground).shadow_md().occlude().child(entries))
    }

    fn host_details(&self, cx: &App) -> Div {
        let theme = cx.theme();
        let mut details = column().gap_2().p_2();
        if self.state.hosts.is_empty() {
            return details.child(self.link_error.clone().unwrap_or_else(|| "Connecting to Baude…".into()));
        }
        for (id, host) in &self.state.hosts {
            let name = host.info.as_ref().and_then(|info| info.name.clone()).unwrap_or_else(|| id.clone());
            let status = match &host.link {
                client_core::state::LinkState::Connecting => "Connecting…".to_owned(),
                client_core::state::LinkState::Connected => "Connected".to_owned(),
                client_core::state::LinkState::Disconnected(reason) => format!("Lost the connection to {name}. {reason}"),
            };
            details = details.child(column().child(div().font_semibold().child(name))
                .child(div().text_color(theme.muted_foreground).text_sm().child(status)));
        }
        details
    }

    fn inbox(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut content = column().id("inbox-rows").overflow_y_scroll().gap_2();
        let mut asks: Vec<_> = self.state.hosts.values().flat_map(|host| &host.inbox).collect();
        asks.sort_by(|a, b| b.at.as_f64().partial_cmp(&a.at.as_f64()).unwrap_or(std::cmp::Ordering::Equal));
        if asks.is_empty() {
            content = content.child(div().text_color(theme.muted_foreground).child("No asks"));
        }
        for ask in asks {
            let who = ask.bot.clone().flatten().or_else(|| ask.chat.clone().flatten()).unwrap_or_default();
            if let Some(version) = ask.versions.last() {
                let value = serde_json::to_value(version).unwrap_or_default();
                let title = value["title"].as_str().unwrap_or("Inbox");
                content = content.child(column().rounded_lg().p_3().bg(theme.secondary)
                    .child(div().font_semibold().child(title.to_owned()))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(who)));
            }
        }
        page("Inbox", cx).child(content)
    }

    fn chat(&self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let history = Rc::clone(&self.history);
        let entity = cx.entity().downgrade();
        let disclosed = self.disclosed.clone();
        let transcript = list(self.list.clone(), move |index, window, cx| {
            let item = &history.blocks[index];
            transcript_item(item, index, &disclosed, &entity, window, cx)
        }).flex_1().min_h_0().w_full();
        let working = self.current().is_some_and(|chat| chat.state == Some(SessionState::Working));
        let waiting = self.current().is_some_and(|chat| chat.state == Some(SessionState::Waiting));
        let available = if self.view.selected_chat.is_some() { self.current_client().is_some() } else { self.connected() };
        let empty = self.history.blocks.is_empty();
        let mut center = column().flex_1().bg(theme.list);
        if !self.view.chats.is_empty() {
            let tabs = self.view.chats.iter().fold(row().id("chat-tabs").overflow_x_scroll().flex_shrink_0().px_2().gap_1(), |tabs, pane| {
                let key = pane.chat.clone();
                let label = self.state.hosts.get(&key.host).and_then(|host| host.chats.iter().find(|row| row.id == key.id))
                    .map(desktop::chat_title).unwrap_or("New session");
                let selected = self.view.selected_chat.as_ref() == Some(&key);
                let art = self.artwork.tab(selected);
                let tab = button(SharedString::from(format!("tab:{}:{}", key.host, key.id)), label.to_owned())
                    .when(selected && art.is_none(), |button| button.outline())
                    .on_click(cx.listener(move |this, _, window, cx| this.open_chat(key.clone(), window, cx)));
                tabs.child(if let Some(art) = art {
                    art.wrap(tab).into_any_element()
                } else {
                    tab.into_any_element()
                })
            });
            center = center.child(tabs.bg(theme.tab_bar));
        }
        let composer = row().relative().items_end().gap_2().p_2().rounded_lg().border_1()
            .border_color(theme.input).bg(theme.background)
            .child(div().flex_1().min_w_0().child(Input::new(&self.composer).appearance(false)))
            .child(if working {
                Button::new("stop").danger().small().label("Stop").on_click(cx.listener(
                    |this, _, window, cx| this.setting(ChatSetting::Interrupt, window, cx),
                ))
            } else {
                Button::new("send").primary().small().label("Send").tooltip("Send (Ctrl+Enter)")
                    .disabled(self.pending || !available || self.composer.read(cx).value().trim().is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
            });
        let mut status = row().h(px(32.)).gap_3().text_sm().text_color(theme.muted_foreground).min_w_0();
        if let Some(chat) = self.current() {
            if let Some(cwd) = chat.cwd.as_ref().and_then(|cwd| cwd.as_deref()) {
                status = status.child(row().gap_1().child(icon("adwaita/folder-symbolic.svg")).child(desktop::folder_leaf(cwd).to_owned()));
            }
            if let Some(context) = chat.context.as_ref().and_then(Option::as_ref) {
                let context = serde_json::to_value(context).unwrap_or_default();
                if let Some(used) = context["totalTokens"].as_f64() {
                    let usage = context["maxTokens"].as_f64().filter(|max| *max > 0.)
                        .map(|max| format!("{:.0}% context", used / max * 100.))
                        .unwrap_or_else(|| format!("{used:.0} tokens"));
                    status = status.child(usage);
                }
            }
        }
        if let Some(cost) = self.history.cost {
            status = status.child(format!("${cost:.2}"));
        }
        if working || waiting || self.pending {
            status = status.child(if waiting { "Waiting for your answer" } else if working { "Working…" } else { "Sending…" });
        }
        if let Some(failure) = &self.failure {
            status = status.child(div().flex_1().min_w_0().truncate().child(failure.clone()));
        }
        center = center
            .child(if empty { div().flex_1().min_h_0().into_any_element() } else { transcript.into_any_element() })
            .child(column().flex_shrink_0().w_full().max_w(px(910.)).mx_auto().px_5()
                .child(composer).child(status));
        div().flex().flex_1().min_h_0().child(center)
            .when(self.view.side_panel_open, |el| el.child(self.side_panel(cx)))
    }

    fn side_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let controls = row().id("panel-pages").w_full().overflow_x_scroll().p_1().gap_1()
            .children(PANELS.iter().map(|(page, name, path)| {
                let page = *page;
                let active = self.panel == page;
                let tab = button(*name, "").tooltip(*name).child(icon(path))
                    .when(active && self.artwork.tab(true).is_none(), |button| button.outline())
                    .on_click(cx.listener(move |this, _, _, cx| { this.panel = page; cx.notify(); }));
                if let Some(art) = self.artwork.tab(active) { art.wrap(tab).into_any_element() } else { tab.into_any_element() }
            }));
        let (_, label, _) = PANELS.iter().find(|(page, _, _)| *page == self.panel).unwrap();
        let mut contents = column().id("panel-content").overflow_y_scroll().p_3().gap_2()
            .child(div().font_semibold().child(*label));
        if self.panel == Panel::Processes {
            let commands = self.current().and_then(|chat| chat.commands.as_deref()).unwrap_or_default();
            if commands.is_empty() {
                contents = contents.child(div().text_sm().text_color(theme.muted_foreground).child("No processes"));
            }
            for command in commands {
                contents = contents.child(row().p_2().gap_2().bg(theme.secondary).rounded_md()
                    .child(icon("adwaita/utilities-terminal-symbolic.svg"))
                    .child(div().min_w_0().truncate().child(command.what.clone().unwrap_or_else(|| "Running".into()))));
            }
        }
        column().w(px(288.)).flex_shrink_0().bg(theme.sidebar).border_l_1().border_color(theme.border)
            .child(controls).child(contents)
    }
}

fn filter_label(label: &str, count: usize) -> String {
    if count == 0 { format!("{label}  ▾") } else { format!("{label} ({count})  ▾") }
}

fn page(title: &'static str, cx: &App) -> Div {
    column().flex_1().p_5().gap_4().bg(cx.theme().list)
        .child(div().text_xl().font_semibold().child(title))
}

fn menu_button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, selected: bool) -> Button {
    button(id, label).w_full().justify_start().when(selected, |button| button.outline())
}

fn transcript_item(
    item: &ChatBlock,
    index: usize,
    disclosed: &BTreeSet<(usize, &'static str)>,
    shell: &gpui::WeakEntity<Shell>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let card = match item {
        ChatBlock::User(text) => row().justify_end()
            .child(div().max_w(gpui::relative(0.86)).rounded_lg().bg(theme.secondary).p_3()
                .child(TextView::markdown(("user", index), text.clone(), window, cx).selectable(true))),
        ChatBlock::Reply(text) => column().child(
            TextView::markdown(("reply", index), text.clone(), window, cx).selectable(true),
        ),
        ChatBlock::Thinking(text) => {
            let mut thinking = column().text_color(theme.muted_foreground);
            thinking = thinking.child(disclosure(shell, index, "Thinking"));
            if disclosed.contains(&(index, "Thinking")) {
                thinking = thinking.child(TextView::markdown(("thinking", index), text.clone(), window, cx).selectable(true));
            }
            thinking
        }
        ChatBlock::Tool(tool) => {
            let mut tool_card = column().gap_1().p_2().border_1().border_color(theme.border).bg(theme.background).rounded_md()
                .child(row().gap_2().min_w_0()
                    .child(div().text_color(if tool.failed { theme.danger } else if tool.output.is_some() { theme.success } else { theme.muted_foreground })
                        .child(if tool.failed { "×" } else if tool.output.is_some() { "✓" } else { "·" }))
                    .child(div().font_semibold().child(tool.name.clone()))
                    .child(div().flex_1().truncate().text_sm().text_color(theme.muted_foreground).child(tool.description.clone()))
                    .child(disclosure(shell, index, if tool.name == "Bash" { "Command" } else { "Input" }))
                    .when(tool.output.is_some(), |row| row.child(disclosure(shell, index, "Output"))));
            if disclosed.contains(&(index, "Input")) || disclosed.contains(&(index, "Command")) {
                tool_card = tool_card.child(code("tool-input", index, &tool.input, window, cx));
            }
            if disclosed.contains(&(index, "Output")) && let Some(output) = &tool.output {
                tool_card = tool_card.child(code("tool-output", index, output, window, cx));
            }
            tool_card
        }
    };
    column().w_full().max_w(px(910.)).mx_auto().px_5().py_2().child(card).into_any_element()
}

fn disclosure(shell: &gpui::WeakEntity<Shell>, index: usize, label: &'static str) -> Button {
    let shell = shell.clone();
    button((label, index), label).on_click(move |_, _, cx| {
        let _ = shell.update(cx, |this, cx| {
            if !this.disclosed.remove(&(index, label)) { this.disclosed.insert((index, label)); }
            cx.notify();
        });
    })
}

fn code(id: &'static str, index: usize, value: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let run = value.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((run + 1).max(3));
    div().id((id, index)).max_h(px(320.)).overflow_y_scroll()
        .child(TextView::markdown((id, index), format!("{fence}\n{value}\n{fence}"), window, cx).selectable(true))
        .into_any_element()
}

pub(super) struct ChromeArt {
    normal: Option<Rc<Slice>>,
    selected: Option<Rc<Slice>>,
}

impl ChromeArt {
    pub(super) fn new(theme: &baude_theme::Theme) -> Self {
        let tab = theme.artwork().and_then(|artwork| Some((artwork, artwork.skin.as_ref()?.tabs.as_ref()?)));
        let make = |selected| tab.and_then(|(artwork, spec)| Slice::new(spec, spec.image(artwork, selected)?)).map(Rc::new);
        Self { normal: make(false), selected: make(true) }
    }

    fn tab(&self, selected: bool) -> Option<&Rc<Slice>> {
        if selected { self.selected.as_ref().or(self.normal.as_ref()) } else { self.normal.as_ref() }
    }
}

struct Piece {
    image: Arc<RenderImage>,
    width: f32,
}

struct Slice {
    normal: Vec<Piece>,
    retina: Option<Vec<Piece>>,
    height: f32,
    padding: [u32; 4],
    ink: Option<Hsla>,
}

impl Slice {
    fn new(spec: &baude_theme::ThreeSlice, art: baude_theme::Image<'_>) -> Option<Self> {
        Some(Self {
            normal: Self::pieces(art.art, art.middle, spec.slice, 1)?,
            retina: art.art2x.and_then(|art2x| Self::pieces(art2x, art.middle2x, spec.slice, 2)),
            height: spec.height as f32,
            padding: spec.padding,
            ink: art.ink.and_then(|ink| gpui::Rgba::try_from(ink.css().as_str()).ok()).map(Into::into),
        })
    }

    fn pieces(bytes: &[u8], underlay: Option<&[u8]>, [left, right]: [u32; 2], scale: u32) -> Option<Vec<Piece>> {
        let art = decode_image(bytes)?;
        let [left, right] = [left.checked_mul(scale)?, right.checked_mul(scale)?];
        let width = art.width();
        let center = width.checked_sub(left.checked_add(right)?)?;
        if center == 0 || art.height() == 0 { return None; }
        let mut pieces: Vec<_> = [(0, left), (left, center), (width - right, right)].into_iter().map(|(offset, width)| {
            let image = image::imageops::crop_imm(&art, offset, 0, width, art.height()).to_image();
            Piece { image: render_image(image), width: width as f32 / scale as f32 }
        }).collect();
        if let Some(underlay) = underlay.and_then(decode_image) {
            pieces.push(Piece { image: render_image(underlay), width: 0. });
        }
        Some(pieces)
    }

    fn wrap(self: &Rc<Self>, content: impl IntoElement) -> Div {
        let art = Rc::clone(self);
        let [top, right, bottom, left] = self.padding.map(|value| px(value as f32));
        row().relative().flex_shrink_0().min_h(px(self.height))
            .pt(top).pr(right).pb(bottom).pl(left)
            .when_some(self.ink, |element, ink| element.text_color(ink))
            .child(canvas(|_, _, _| {}, move |bounds, (), window, _| art.paint(bounds, window)).absolute().inset_0())
            .child(content)
    }

    fn paint(&self, bounds: Bounds<gpui::Pixels>, window: &mut Window) {
        let pieces = if window.scale_factor() >= 1.5 { self.retina.as_ref().unwrap_or(&self.normal) } else { &self.normal };
        let [left, middle, right] = &pieces[..3] else { return };
        let outer = f32::from(bounds.size.width);
        let cap_scale = (outer / (left.width + right.width).max(outer)).min(1.);
        let left_width = left.width * cap_scale;
        let right_width = right.width * cap_scale;
        let width = (outer - left_width - right_width).max(0.);
        let repeats = (width / middle.width).round().max(1.) as usize;
        let tile = width / repeats as f32;
        let mut paint = |piece: &Piece, x: f32, width: f32| {
            if width <= 0. { return; }
            let frame = Bounds::new(bounds.origin + point(px(x), px(0.)), size(px(width), bounds.size.height));
            let _ = window.paint_image(frame, Corners::default(), Arc::clone(&piece.image), 0, false);
        };
        if let Some(underlay) = pieces.get(3) {
            paint(underlay, (left_width - 1.).max(0.), width + 2.);
        }
        paint(left, 0., left_width);
        for i in 0..repeats {
            paint(middle, left_width + i as f32 * tile, tile);
        }
        paint(right, outer - right_width, right_width);
    }
}

fn decode_image(bytes: &[u8]) -> Option<RgbaImage> {
    let image = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.decode().ok()?;
    Some(image.into_rgba8())
}

fn render_image(mut rgba: RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() { pixel.0.swap(0, 2); }
    Arc::new(RenderImage::new([Frame::new(rgba)]))
}
