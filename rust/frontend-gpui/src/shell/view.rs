//! The window drawn: the header bar, the sessions sidebar, the chat (transcript, composer, status line) and the side
//! panel, in the Python app's layout (baudewindow.py, sessionsidebar.py, chatview.py, composerview.py, sidepanel.py)
//! and sizes (schema/tokens), dressed by the theme's skin where it has one.

use std::rc::Rc;

use client_core::{
    chat::{self, ChatSetting},
    copy::say,
    desktop::{self, Dot},
    wire::types::SessionState,
};
use gpui::{
    AnyElement, ClickEvent, Context, Corner, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, anchored, deferred, div, img, list, prelude::FluentBuilder, px, relative,
    svg,
};
use gpui_component::{
    ActiveTheme, IconName, Selectable, Sizable, ThemeMode, TitleBar,
    button::{Button, ButtonVariants},
    input::Input,
};

use super::{
    Menu, Panel, Shell,
    skin::{Skin, hsla},
};

/// The side panel's pages: their copy key, icon (sidepanel.py's), and whether this slice has built them. Those it
/// hasn't stay in the switcher, as in the Python app, but can't be picked.
const PANELS: &[(Panel, &str, &str, bool)] = &[
    (
        Panel::Subagents,
        "side_panel.subagents",
        "adwaita/system-users-symbolic.svg",
        false,
    ),
    (
        Panel::Processes,
        "side_panel.processes",
        "adwaita/utilities-terminal-symbolic.svg",
        true,
    ),
    (
        Panel::SideQuestions,
        "side_panel.side_questions",
        "adwaita/dialog-question-symbolic.svg",
        false,
    ),
    (
        Panel::Artifacts,
        "side_panel.artifacts",
        "adwaita/web-browser-symbolic.svg",
        false,
    ),
    (
        Panel::Files,
        "lookup.files",
        "adwaita/folder-symbolic.svg",
        false,
    ),
    (
        Panel::Git,
        "git.title",
        "adwaita/media-playlist-shuffle-symbolic.svg",
        false,
    ),
    (
        Panel::Signal,
        "side_panel.signal",
        "adwaita/insert-link-symbolic.svg",
        false,
    ),
];

/// The side panel pages' icons, in order (the shelf's presents carry them).
pub(super) fn panel_icons() -> Vec<&'static str> {
    PANELS.iter().map(|(_, _, icon, _)| *icon).collect()
}

const SIDEBAR_WIDTH: f32 = 250.;
const PANEL_WIDTH: f32 = 362.;

/// Sizes from schema/tokens, read once per frame from the theme.
#[derive(Clone, Copy)]
struct Metrics {
    body: f32,
    caption: f32,
    bar: f32,
    chat_max: f32,
    chat_tighten: f32,
    chat_h: f32,
    message: f32,
    card: f32,
    composer: f32,
}

impl Metrics {
    fn of(theme: &baude_theme::Theme) -> Self {
        let n = |path, fallback| {
            theme
                .number(baude_theme::Mode::Light, path)
                .unwrap_or(fallback)
        };
        Self {
            body: n("font.body", 15.),
            caption: n("font.caption", 12.5),
            bar: n("gap.bar", 46.),
            chat_max: n("gap.chat-max", 860.),
            chat_tighten: n("gap.chat-tighten", 600.),
            chat_h: n("gap.chat-h", 16.),
            message: n("gap.message", 8.),
            card: n("radius.card", 8.),
            composer: n("radius.composer", 12.),
        }
    }
}

fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

fn icon(path: &'static str) -> gpui::Svg {
    svg().path(path).size(px(16.)).flex_shrink_0()
}

fn tinted(path: &'static str, color: Hsla) -> impl IntoElement {
    icon(path).text_color(color)
}

/// A flat button with an icon only, tinted (the chrome's: chat_chrome.rs).
pub(super) fn flat_icon(id: impl Into<gpui::ElementId>, path: &'static str, color: Hsla) -> Button {
    flat(id).child(tinted(path, color))
}

/// A menu's entry (the chrome's: chat_chrome.rs).
pub(super) fn menu_button_pub(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Button {
    menu_button(id, label, selected)
}

/// A flat header or sidebar button: an icon, a label, or both (pressed: the toggle's shade).
fn flat(id: impl Into<gpui::ElementId>) -> Button {
    Button::new(id).ghost().small()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let skin = self.skin.clone();
        let metrics = Metrics::of(&self.package);
        let scened = skin.scened();
        // (a theme's ui font; its label font is only for the presents' tags)
        let ui_font = skin.font("ui").unwrap_or(theme.font_family.clone());
        let header = self.header(&skin, metrics, cx);
        let sidebar = self.sidebar.then(|| self.sidebar_view(&skin, metrics, cx));
        self.show_scene(metrics, window);
        let body = self.chat(&skin, metrics, window, cx);
        let body = self.chrome_chat(body, cx);
        let panel = self
            .view
            .side_panel_open
            .then(|| self.side_panel(&skin, metrics, cx));
        // (a click outside an open menu closes it; the menu itself hangs from its button)
        let dismiss = self.menu.map(|_| {
            div()
                .id("dismiss-menu")
                .absolute()
                .inset_0()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
        });
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .when(!scened, |el| el.bg(theme.background))
            .text_color(theme.foreground)
            .font_family(ui_font)
            .text_size(px(metrics.body))
            .children(match self.scene_frame.clone() {
                Some(frame) => Some(
                    div()
                        .absolute()
                        .inset_0()
                        .child(img(frame).size_full().object_fit(gpui::ObjectFit::Fill)),
                ),
                None => skin.backdrop(),
            })
            .child(
                column().absolute().inset_0().child(header).child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .children(sidebar)
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .pb(px(8.))
                                .pr(px(if panel.is_some() { 0. } else { 8. }))
                                .child(body),
                        )
                        .children(panel),
                ),
            )
            .children(dismiss)
            .children(self.chrome_overlays(cx))
            .capture_key_down(
                cx.listener(|this, event, window, cx| this.chrome_key(event, window, cx)),
            )
            .children(self.lightbox.as_ref().map(|lb| {
                let entity = cx.entity().downgrade();
                lb.view(
                    window.viewport_size(),
                    Rc::new(move |what, window, cx| {
                        let _ = entity.update(cx, |this, cx| this.lightbox_act(what, window, cx));
                    }),
                )
            }))
            .track_focus(&self.transcript_focus)
            .on_key_down(
                cx.listener(|this, event, window, cx| this.transcript_key(event, window, cx)),
            )
    }
}

/// A button with its menu hanging under it when open: from its left edge, or (right) its right edge.
fn hang(trigger: impl IntoElement, menu: Option<AnyElement>, right: bool) -> Div {
    div().relative().child(trigger).children(menu.map(|menu| {
        let spot = div().absolute().top_full().mt(px(4.));
        let spot = if right { spot.right_0() } else { spot.left_0() };
        spot.child(
            deferred(
                anchored()
                    .anchor(if right {
                        Corner::TopRight
                    } else {
                        Corner::TopLeft
                    })
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(1),
        )
    }))
}

impl Shell {
    /// What the window shows, told to the theme's scene (themescene.py's Backdrop.look, BaudeWindow.scene_shot and
    /// scene_glass): the shot (home while the chat's empty, else chat), the stage (the chat's area) and the glass over
    /// the scene (the sidebar whole; the chat, or on an empty one the box you write in; the side panel's page), and
    /// the sidebar's top chats (14 at most) for its presents.
    fn show_scene(&mut self, metrics: Metrics, window: &Window) {
        let Some(backdrop) = self.backdrop.as_mut() else {
            return;
        };
        let size = window.viewport_size();
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        let rect = |x: f32, y: f32, width: f32, height: f32| baude_scene::Rect {
            x,
            y,
            width,
            height,
        };
        let left = if self.sidebar { SIDEBAR_WIDTH } else { 0. };
        let panel = self.view.side_panel_open;
        let right = if panel { PANEL_WIDTH } else { 8. };
        let stage = rect(
            left,
            metrics.bar,
            (w - left - right).max(1.),
            (h - metrics.bar - 8.).max(1.),
        );
        let home = self.history.items.is_empty();
        let shot = if home {
            baude_scene::Shot::Home
        } else {
            baude_scene::Shot::Chat
        };
        let mut frost = Vec::new();
        if self.sidebar {
            frost.push(baude_scene::Pane {
                rect: rect(0., metrics.bar, SIDEBAR_WIDTH, h - metrics.bar),
                radius: 0.,
            });
        }
        if home {
            // (the composer and its status line, at the stage's foot)
            let composer = rect(
                stage.x + 10.,
                stage.y + stage.height - 74.,
                stage.width - 20.,
                46.,
            );
            frost.push(baude_scene::Pane {
                rect: composer,
                radius: metrics.composer,
            });
        } else {
            frost.push(baude_scene::Pane {
                rect: stage,
                radius: 4.,
            });
        }
        if panel {
            let top = metrics.bar + 100.;
            frost.push(baude_scene::Pane {
                rect: rect(
                    w - PANEL_WIDTH + 8.,
                    top,
                    PANEL_WIDTH - 16.,
                    (h - top - 8.).max(1.),
                ),
                radius: 0.,
            });
        }
        let items = self
            .frame
            .groups
            .iter()
            .flat_map(|group| group.rows.iter().map(move |row| (group.bots, &row.chat)))
            .take(14)
            .map(|(bot, session)| baude_scene::Item {
                key: session.id.clone(),
                label: desktop::chat_title(session),
                kind: if bot { "bot" } else { "chat" }.into(),
            })
            .collect();
        backdrop.show(super::scene::View {
            size: (w.round() as u32, h.round() as u32),
            shot,
            stage: Some(stage),
            frost,
            items,
        });
    }

    fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    /// The chat's model as the header shows it: its own, the draft's choice, else its host's default.
    fn model_value(&self) -> Option<String> {
        self.current()
            .and_then(|chat| chat.model.clone().flatten())
            .or_else(|| self.draft_options.model.clone())
            .or_else(|| self.frame.models.default.clone())
    }

    fn header(
        &self,
        skin: &Skin,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let ink = if skin.scened() {
            skin.header_ink().unwrap_or(theme.foreground)
        } else {
            theme.foreground
        };
        let title = self
            .current()
            .map(desktop::chat_title)
            .unwrap_or_else(|| say("sidebar.new_session", &[]));
        let title: String = if title.chars().count() > 48 {
            title.chars().take(47).chain(['…']).collect()
        } else {
            title
        };
        let model_value = self.model_value();
        let selected = self.frame.models.find(model_value.as_deref());
        let model_name = selected
            .map(|m| m.label.clone())
            .or(model_value.clone())
            .unwrap_or_default();
        let effort = self
            .current()
            .and_then(|chat| chat.effort.clone().flatten())
            .or(self.draft_options.effort.clone())
            .or_else(|| selected.and_then(|m| m.default_effort.clone()))
            // (none said: the picker's first level, as the Python one shows, while the model has levels)
            .or_else(|| selected.and_then(|m| m.efforts.first().cloned()));
        let modes = chat::permission_modes(model_value.as_deref());
        let mode = self
            .current()
            .and_then(|chat| chat.mode.clone().flatten())
            .or(self.draft_options.mode.clone())
            .unwrap_or_else(|| chat::default_mode(model_value.as_deref()).into());
        let mode_label = modes
            .iter()
            .find(|(v, _)| *v == mode)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| say("report.mode", &[]));
        let fast = self
            .current()
            .map(|chat| chat.fast == Some(true))
            .unwrap_or(self.draft_options.fast);
        let has_efforts = selected.is_some_and(|m| !m.efforts.is_empty());
        let unhealthy = !self.frame.problems.is_empty();
        let health_tip = if unhealthy {
            say(
                "health.tip_items",
                &[("n", self.frame.problems.len().into())],
            )
        } else {
            say("health.tip", &[])
        };
        let mut menu = self
            .menu
            .map(|open| (open, self.menu_view(open, cx).into_any_element()));
        let mut menu_for = |which: Menu| {
            menu.take_if(|(open, _)| *open == which)
                .map(|(_, element)| element)
        };
        let pressed = theme.foreground.opacity(0.1);
        let dropdown = |id: &'static str, label: String, enabled: bool| {
            flat(id).child(
                row()
                    .gap(px(6.))
                    .text_color(if enabled { ink } else { ink.opacity(0.45) })
                    .child(label)
                    .child(tinted(
                        "adwaita/pan-down-symbolic.svg",
                        if enabled { ink } else { ink.opacity(0.45) },
                    )),
            )
        };
        let title_font = skin.font("title");
        let left = row()
            .gap(px(6.))
            .pl(px(8.))
            .child(
                flat("sidebar-toggle")
                    .tooltip(say("window.sidebar_tip", &[]))
                    .when(self.sidebar, |b| b.bg(pressed))
                    .child(gpui_component::Icon::new(IconName::PanelLeft).text_color(ink))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar = !this.sidebar;
                        cx.notify();
                    })),
            )
            .child(hang(
                flat("health-light")
                    .tooltip(health_tip)
                    .child(tinted(
                        if unhealthy {
                            "adwaita/dialog-warning-symbolic.svg"
                        } else {
                            "adwaita/document-open-recent-symbolic.svg"
                        },
                        if unhealthy { theme.warning } else { ink },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Health, cx))),
                menu_for(Menu::Health),
                false,
            ));
        let right = row()
            .gap(px(4.))
            .pr(px(4.))
            .when(selected.is_some_and(|m| m.fast) || fast, |el| {
                el.child(
                    flat("fast")
                        .tooltip(say("chat_header.fast_tip", &[]))
                        .child(tinted(
                            "baude/baude-fast-symbolic.svg",
                            if fast { theme.warning } else { ink },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.setting(ChatSetting::Fast(!fast), cx)
                        })),
                )
            })
            .child(hang(
                flat("model")
                    .tooltip(say("common.model", &[]))
                    .child(
                        row()
                            .gap(px(6.))
                            .text_color(ink)
                            .when(!model_name.is_empty(), |el| {
                                el.child(tinted("baude/baude-claude-symbolic.svg", ink))
                            })
                            .child(model_name)
                            .child(tinted("adwaita/pan-down-symbolic.svg", ink)),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_menu(Menu::Model, cx);
                        if this.menu == Some(Menu::Model) {
                            this.model_search.update(cx, |input, cx| {
                                input.set_value("", window, cx);
                                input.focus(window, cx);
                            });
                        }
                    })),
                menu_for(Menu::Model),
                true,
            ))
            .child(hang(
                dropdown(
                    "effort",
                    effort
                        .as_deref()
                        .map(chat::effort_label)
                        .unwrap_or_else(|| say("meta_settings.effort", &[])),
                    has_efforts,
                )
                .tooltip(say("chat_header.effort_tip", &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if has_efforts {
                        this.toggle_menu(Menu::Effort, cx)
                    }
                })),
                menu_for(Menu::Effort),
                true,
            ))
            .child(hang(
                dropdown("mode", mode_label, true)
                    .tooltip(say("chat_header.mode_tip", &[]))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Mode, cx))),
                menu_for(Menu::Mode),
                true,
            ))
            .child(
                flat("panel-toggle")
                    .tooltip(say("side_panel.toggle_tip", &[]))
                    .when(self.view.side_panel_open, |b| b.bg(pressed))
                    .child(gpui_component::Icon::new(IconName::PanelRight).text_color(ink))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view.side_panel_open = !this.view.side_panel_open;
                        cx.notify();
                    })),
            )
            .child(hang(
                flat("main-menu")
                    .tooltip(say("window.menu_tip", &[]))
                    .child(gpui_component::Icon::new(IconName::Menu).text_color(ink))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Main, cx))),
                menu_for(Menu::Main),
                true,
            ));
        TitleBar::new()
            .h(px(metrics.bar))
            .bg(gpui::transparent_black())
            .border_0()
            .pl_0()
            .child(
                row()
                    .relative()
                    .size_full()
                    .justify_between()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .text_color(ink)
                                    .when_some(title_font, |el, font| {
                                        el.font_family(font).text_size(px(metrics.body * 1.5))
                                    })
                                    .child(title),
                            ),
                    )
                    .child(left)
                    .child(right),
            )
    }

    fn sidebar_view(
        &self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let look = &skin.look;
        let dressed = look.dressed();
        let dim = theme.muted_foreground;
        let host = self
            .host_for_new()
            .and_then(|key| self.frame.hosts.iter().find(|h| h.key == key))
            .filter(|h| !h.local)
            .map(|h| h.label.clone())
            .unwrap_or_else(|| say("senders.local", &[]));
        let mut menu = self
            .menu
            .map(|open| (open, self.menu_view(open, cx).into_any_element()));
        let mut menu_for = |which: Menu| {
            menu.take_if(|(open, _)| *open == which)
                .map(|(_, element)| element)
        };
        let nav_row = |id: &'static str, path: &'static str, label: String| {
            row()
                .id(id)
                .h(px(34.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                .child(icon(path).text_color(theme.foreground))
                .child(label)
        };
        let filters = row()
            .gap(px(8.))
            .px(px(8.))
            .pt(px(6.))
            .text_size(px(metrics.caption))
            .font_weight(FontWeight::BOLD)
            .text_color(dim)
            .child(hang(
                flat("hosts")
                    .child(
                        row()
                            .gap(px(4.))
                            .text_size(px(metrics.caption))
                            .child(filter_label(
                                &say("subscriptions.all_hosts", &[]),
                                self.view.sidebar_hosts.len(),
                            ))
                            .child(tinted("adwaita/pan-down-symbolic.svg", dim)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Hosts, cx))),
                menu_for(Menu::Hosts),
                false,
            ))
            .child(hang(
                flat("groups")
                    .child(
                        row()
                            .gap(px(4.))
                            .text_size(px(metrics.caption))
                            .child(filter_label(
                                &say("sidebar.all_groups", &[]),
                                self.view.sidebar_groups.len(),
                            ))
                            .child(tinted("adwaita/pan-down-symbolic.svg", dim)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Groups, cx))),
                menu_for(Menu::Groups),
                false,
            ));
        let head = column()
            .gap(px(2.))
            .p(px(6.))
            .child(
                row()
                    .justify_between()
                    .child(
                        nav_row(
                            "new",
                            "adwaita/document-new-symbolic.svg",
                            say("sidebar.new_session", &[]),
                        )
                        .flex_1()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cwd = this.cwd.clone();
                            this.start(cwd, None, cx)
                        })),
                    )
                    .child(hang(
                        flat("new-host")
                            .tooltip(say("sidebar.host_picker_tip", &[]))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .text_color(dim)
                                    .child(host)
                                    .child(tinted("adwaita/pan-down-symbolic.svg", dim)),
                            )
                            .on_click(
                                cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Host, cx)),
                            ),
                        menu_for(Menu::Host),
                        true,
                    )),
            )
            .child(
                nav_row(
                    "folder",
                    "adwaita/folder-open-symbolic.svg",
                    say("feedback.open_folder", &[]),
                )
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new(say("sidebar.open_folder_tip", &[]))
                        .build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.folder_dialog(window, cx))),
            )
            .child(
                div().pt(px(4.)).child(
                    Input::new(&self.search)
                        .prefix(icon("adwaita/system-search-symbolic.svg").text_color(dim))
                        .cleanable(true),
                ),
            )
            .child(filters);
        let head = if dressed {
            skin.glass(head).mx(px(6.)).mt(px(6.))
        } else {
            head
        };

        let mut rows = column()
            .id("session-list")
            .flex_1()
            .overflow_y_scroll()
            .pb(px(12.))
            .gap(px(if dressed { 8. } else { 0. }));
        let folder_ink = skin.header_ink().filter(|_| dressed);
        for group in &self.frame.groups {
            let folded = self.view.folded_groups.contains(&group.key);
            let key = group.key.clone();
            let color = if group.current {
                if dressed { skin.gold() } else { theme.link }
            } else {
                folder_ink.unwrap_or(dim)
            };
            let heading = row()
                .id(SharedString::from(format!("group:{}", group.key)))
                .justify_between()
                .px(px(12.))
                .pt(px(if dressed { 10. } else { 14. }))
                .pb(px(4.))
                .cursor_pointer()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(color)
                        .when(!dressed || skin.font("title").is_none(), |el| {
                            el.text_size(px(metrics.caption))
                                .font_weight(FontWeight::BOLD)
                                .when(!group.current && !dressed, |el| el.opacity(1.))
                        })
                        .when_some(skin.font("title").filter(|_| dressed), |el, font| {
                            el.font_family(font).text_size(px(metrics.body * 1.45))
                        })
                        .child(group.title.clone()),
                )
                .when(group.start_in.is_some(), |el| {
                    el.child(
                        gpui_component::Icon::new(IconName::Plus)
                            .size_4()
                            .text_color(folder_ink.unwrap_or(theme.foreground)),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.view.folded_groups.remove(&key) {
                        this.view.folded_groups.insert(key.clone());
                    }
                    cx.notify();
                }));
            rows = rows.child(heading);
            if folded {
                continue;
            }
            for chat_row in &group.rows {
                let chat = &chat_row.item();
                let active = self.view.selected_chat.as_ref() == Some(chat);
                let title = desktop::chat_title(&chat_row.chat);
                let dot = match chat_row.dot {
                    Dot::Working => Some(dim),
                    Dot::Waiting => Some(theme.warning),
                    Dot::Done | Dot::Inactive => None,
                };
                let indent = px(14. * chat_row.depth as f32);
                let item = chat.clone();
                let content = row()
                    .id(SharedString::from(format!("{}:{}", chat.host, chat.id)))
                    .gap(px(8.))
                    .pl(indent)
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .children(dot.map(|color| div().size(px(8.)).rounded_full().bg(color)))
                    .cursor_pointer()
                    .on_mouse_down(gpui::MouseButton::Right, {
                        let item = item.clone();
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            this.open_row_menu(item.clone(), event.position, cx)
                        })
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if !this.row_clicked(&item, event) {
                            this.open_chat(item.clone(), window, cx)
                        }
                        cx.notify();
                    }));
                let (lit, cut) = self.row_lit(chat);
                let content = content.when(cut, |el| el.opacity(0.55));
                rows = rows.child(if dressed {
                    let kind = look.card_for(&chat.id, 0, group.bots);
                    skin.card(&kind, &chat.id, active, div().child(content))
                        .mx(px(12.))
                } else {
                    div()
                        .mx(px(10.))
                        .px(px(4.))
                        .h(px(29.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                        .when(lit, |el| el.bg(theme.primary.opacity(0.25)))
                        .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                        .child(content.w_full().px(px(1.)))
                });
            }
        }
        column()
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .child(head)
            .children(self.host_note(cx))
            .child(rows)
            .children(self.update_bar(cx))
            .when(!skin.scened(), |el| el.bg(theme.sidebar))
    }

    fn menu_view(&self, menu: Menu, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let mut entries = column()
            .id("menu-entries")
            .gap_px()
            .max_h(px(420.))
            .overflow_y_scroll();
        match menu {
            Menu::Health => {
                let lines: Vec<String> = if self.frame.problems.is_empty() {
                    self.frame
                        .hosts
                        .iter()
                        .map(|h| match &h.link {
                            Some(link) => format!("{}: {link}", h.label),
                            None => h.label.clone(),
                        })
                        .collect()
                } else {
                    self.frame.problems.clone()
                };
                for line in lines {
                    entries = entries.child(div().p(px(8.)).text_sm().child(line));
                }
            }
            Menu::Main => {
                for (mode, key) in [
                    (ThemeMode::Light, "phone_settings.light"),
                    (ThemeMode::Dark, "phone_settings.dark"),
                ] {
                    entries = entries.child(
                        menu_button(key, say(key, &[]), mode == theme.mode).on_click(cx.listener(
                            move |this, _, window, cx| {
                                gpui_component::Theme::change(mode, Some(window), cx);
                                this.menu = None;
                                cx.notify();
                            },
                        )),
                    );
                }
                entries = entries.child(
                    menu_button("load-theme", say("theme_packages.install", &[]), false)
                        .on_click(cx.listener(|this, _, window, cx| this.load_theme(window, cx))),
                );
                entries = entries.child(
                    menu_button(
                        "default-theme",
                        say("meta_settings.effort_default", &[]),
                        false,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Ok(theme) = baude_theme::Theme::from_files("Default", None, None) {
                            this.set_theme(theme, window, cx);
                        }
                        this.menu = None;
                        cx.notify();
                    })),
                );
            }
            Menu::Host | Menu::Hosts | Menu::Groups => {
                let choices: Vec<(String, String)> = if menu == Menu::Groups {
                    self.frame.all_groups.clone()
                } else {
                    self.frame
                        .hosts
                        .iter()
                        .map(|h| (h.key.clone(), h.label.clone()))
                        .collect()
                };
                for (key, label) in choices {
                    let picked = match menu {
                        Menu::Host => self.host_for_new().as_ref() == Some(&key),
                        Menu::Hosts => self.view.sidebar_hosts.contains(&key),
                        _ => self.view.sidebar_groups.contains(&key),
                    };
                    let button = menu_button(SharedString::from(key.clone()), label, picked);
                    let button = if menu == Menu::Groups {
                        super::chat_chrome::group_row_menu(button, &key, cx)
                    } else {
                        button
                    };
                    let groups_menu = menu == Menu::Groups;
                    entries = entries.child(button.on_click(cx.listener(
                        move |this, event: &ClickEvent, _, cx| {
                            let modifiers = event.modifiers();
                            let additive =
                                modifiers.shift || modifiers.platform || modifiers.control;
                            match menu {
                                Menu::Host => {
                                    this.new_host = Some(key.clone());
                                    this.menu = None;
                                }
                                Menu::Hosts => desktop::pick_filter(
                                    &mut this.view.sidebar_hosts,
                                    &key,
                                    additive,
                                ),
                                _ => desktop::pick_filter(
                                    &mut this.view.sidebar_groups,
                                    &key,
                                    additive,
                                ),
                            }
                            if groups_menu {
                                // (the picks kept: P655)
                                let picks = this.view.sidebar_groups.clone();
                                if let Some(settings) = &this.chrome.settings {
                                    let _ =
                                        settings.update(client_core::groups::picked_saved(&picks));
                                }
                            }
                            if !additive {
                                this.menu = None;
                            }
                            this.refresh(cx);
                        },
                    )));
                }
            }
            Menu::Model | Menu::Mode | Menu::Effort => {
                let picked_model = self.model_value();
                let mut options = Vec::new();
                match menu {
                    Menu::Model => {
                        entries = entries.child(Input::new(&self.model_search).small());
                        let query = self.model_search.read(cx).value().to_lowercase();
                        for model in self.frame.models.models.iter().filter(|m| {
                            m.label.to_lowercase().contains(&query)
                                || m.value.to_lowercase().contains(&query)
                        }) {
                            let picked = self
                                .frame
                                .models
                                .find(picked_model.as_deref())
                                .is_some_and(|choice| choice.value == model.value);
                            options.push((
                                model.value.clone(),
                                model.label.clone(),
                                picked,
                                ChatSetting::Model(model.value.clone()),
                            ));
                        }
                    }
                    Menu::Effort => {
                        if let Some(model) = self.frame.models.find(picked_model.as_deref()) {
                            let effort = self
                                .current()
                                .and_then(|chat| chat.effort.clone().flatten())
                                .or(self.draft_options.effort.clone())
                                .or(model.default_effort.clone());
                            for level in &model.efforts {
                                options.push((
                                    level.clone(),
                                    chat::effort_label(level),
                                    effort.as_ref() == Some(level),
                                    ChatSetting::Effort(level.clone()),
                                ));
                            }
                        }
                    }
                    _ => {
                        let mode = self
                            .current()
                            .and_then(|chat| chat.mode.clone().flatten())
                            .or(self.draft_options.mode.clone());
                        options.extend(
                            chat::permission_modes(picked_model.as_deref())
                                .into_iter()
                                .map(|(value, label)| {
                                    (
                                        value.to_string(),
                                        label,
                                        mode.as_deref() == Some(value),
                                        ChatSetting::Mode(value.to_string()),
                                    )
                                }),
                        );
                    }
                }
                for (id, label, picked, setting) in options {
                    entries =
                        entries.child(menu_button(SharedString::from(id), label, picked).on_click(
                            cx.listener(move |this, _, _, cx| this.setting(setting.clone(), cx)),
                        ));
                }
            }
        }
        if menu == Menu::Groups {
            entries = super::chat_chrome::groups_extra(self, entries, cx);
        }
        let width = match menu {
            Menu::Health => 320.,
            Menu::Main => 220.,
            Menu::Model => 290.,
            Menu::Effort => 200.,
            Menu::Mode => 215.,
            Menu::Host => 194.,
            Menu::Hosts | Menu::Groups => 224.,
        };
        column()
            .id("menu")
            .w(px(width))
            .p_1()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_md()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(entries)
    }

    fn chat(
        &self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        // (the transcript's column as Adw.Clamp sizes the Python one: its maximum, narrowing as the inside does)
        let mut metrics = metrics;
        // (the chat's zoom: its text, not the window's)
        let zoom = self.chrome.zoom.zoom as f32;
        metrics.body *= zoom;
        let gates = self.chrome.gates;
        let found = self.found_part();
        let left = if self.sidebar { SIDEBAR_WIDTH } else { 0. };
        let right = if self.view.side_panel_open {
            PANEL_WIDTH
        } else {
            8.
        };
        metrics.chat_max = clamp_width(
            f32::from(window.viewport_size().width) - left - right - 2.,
            metrics.chat_max,
            metrics.chat_tighten,
        );
        let history = Rc::clone(&self.history);
        let rows = Rc::clone(&self.rows);
        let entity = cx.entity().downgrade();
        let accent = theme.ring;
        let chat = self.current().cloned();
        let folder = chat
            .as_ref()
            .and_then(|c| c.cwd.clone().flatten())
            .map(std::path::PathBuf::from);
        let mine = self
            .view
            .selected_chat
            .as_ref()
            .is_none_or(|item| self.frame.local.as_deref() == Some(item.host.as_str()));
        let ctx = super::transcript::Ctx {
            paths: client_core::transcript::Paths {
                base: folder.clone(),
                home: if mine {
                    self.home.clone().map(std::path::PathBuf::from)
                } else {
                    None
                },
                // (another host's paths: not looked for here, so not made links)
                remote: (!mine).then(|| std::sync::Arc::new(|_: &str| false) as _),
            },
            repo: folder
                .filter(|_| mine)
                .and_then(|f| client_core::transcript::links::repo_of(&f)),
            open: Rc::clone(&self.opened),
            act: Rc::new(move |act, window, cx| {
                let _ = entity.update(cx, |this, cx| this.act(act, window, cx));
            }),
            look: super::transcript::Look::of(
                &self.package,
                &theme,
                f32::from(window.viewport_size().height) - metrics.bar - 120.,
            ),
            claude: chat
                .as_ref()
                .and_then(|c| c.model.clone().flatten())
                .is_none_or(|m| client_core::models::program(&m) == "claude"),
            artifacts: Rc::new(history.artifacts.clone()),
            focus: self.transcript_focus.clone(),
            can_revert: chat
                .as_ref()
                .is_some_and(|c| c.state != Some(SessionState::Working))
                && chat
                    .as_ref()
                    .and_then(|c| c.model.clone().flatten())
                    .is_none_or(|m| client_core::models::program(&m) == "claude"),
            row: 0,
        };
        let transcript = list(self.list.clone(), move |index, _window, _cx| {
            let ctx = super::transcript::Ctx {
                row: index,
                ..ctx.clone()
            };
            let Some(row) = rows.get(index) else {
                return div().into_any_element();
            };
            let marked = found.is_some_and(|f| row.items().contains(&f));
            div()
                .w_full()
                .flex()
                .justify_center()
                .when(marked, |d| d.border_l_2().border_color(accent))
                .px(px(metrics.chat_h))
                .py(px(metrics.message / 2.))
                .child(
                    div()
                        .w_full()
                        .max_w(px(metrics.chat_max))
                        .child(super::transcript::row(&history, row, &ctx)),
                )
                .into_any_element()
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .pt(px(8.));
        let working = self
            .current()
            .is_some_and(|chat| chat.state == Some(SessionState::Working));
        let border = theme.border;
        let glass = skin.look.glass.filter(|_| skin.scened());
        // (as themeskin's scene-home rules: while the chat's empty the inside's left clear, a stage for the tree, and
        // the composer sits on glass; once it has something the inside is glass, the scene behind it)
        let home = glass.is_some() && self.history.items.is_empty();
        let mut inside = column()
            .flex_1()
            .rounded(px(4.))
            .border_1()
            .overflow_hidden();
        inside = match glass {
            _ if home => inside.border_color(gpui::transparent_black()),
            Some(glass) => inside
                .border_color(hsla(glass.edge))
                .bg(theme.list.opacity(glass.pane)),
            None => inside.border_color(border).bg(theme.list),
        };
        let send_key = say(
            if cfg!(target_os = "macos") {
                "composer.send_key_mac"
            } else {
                "composer.send_key"
            },
            &[],
        );
        let send = if working {
            flat("stop")
                .child(tinted(
                    "adwaita/media-playback-stop-symbolic.svg",
                    theme.danger,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.setting(ChatSetting::Interrupt, cx)))
        } else {
            Button::new("send")
                .small()
                .outline()
                .tooltip(say("composer.send", &[("key", send_key.as_str().into())]))
                .child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        let composer = row()
            .items_end()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(6.))
            .py(px(3.))
            .rounded(px(metrics.composer))
            .border_1()
            .map(|el| match glass.filter(|_| home) {
                Some(glass) => el.border_color(hsla(glass.edge)).bg(hsla(glass.fill)),
                None => el.border_color(theme.input).bg(theme.list),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pb(px(2.))
                    .child(Input::new(&self.composer).appearance(false)),
            )
            .child(send);
        let chip = |text: String| {
            div()
                .px(px(5.))
                .rounded(px(4.))
                .bg(theme.foreground.opacity(0.08))
                .font_family(theme.mono_font_family.clone())
                .text_size(px(metrics.caption * 0.85))
                .child(text)
        };
        let host = self
            .view
            .selected_chat
            .as_ref()
            .and_then(|chat| self.frame.hosts.iter().find(|h| h.key == chat.host))
            .filter(|h| !h.local)
            .map(|h| h.label.clone())
            .unwrap_or_else(|| say("senders.local", &[]));
        let cwd = self
            .current()
            .and_then(|chat| chat.cwd.clone().flatten())
            .or(self.cwd.clone())
            .unwrap_or_default();
        let cwd = desktop::pretty_path(&cwd, self.home.as_deref());
        let cost = self.history.cost.unwrap_or(0.);
        let context = self
            .current()
            .and_then(|chat| chat.context.clone().flatten())
            .and_then(|context| serde_json::to_value(context).ok());
        let used = context
            .as_ref()
            .and_then(|c| c["totalTokens"].as_f64().or(c["tokens"].as_f64()));
        let max = context
            .as_ref()
            .and_then(|c| c["maxTokens"].as_f64().or(c["max"].as_f64()))
            .unwrap_or(200_000.);
        // (as the Python meter: a dash until the chat has said how much of its context it's used)
        let meter_text = match used {
            Some(used) => format!("{} / {}", tokens(used), tokens(max)),
            None => "—".to_owned(),
        };
        let fraction = used.map(|u| (u / max).clamp(0., 1.) as f32).unwrap_or(0.);
        let meter = div()
            .relative()
            .w(px(110.))
            .h(px(15.))
            .rounded(px(6.))
            .bg(theme.foreground.opacity(0.1))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(fraction))
                    .bg(theme.primary),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(metrics.caption * 0.85))
                    .text_color(theme.muted_foreground)
                    .child(meter_text),
            );
        let status = row()
            .h(px(26.))
            .gap(px(12.))
            .px(px(2.))
            .text_size(px(metrics.caption))
            .text_color(theme.muted_foreground)
            .child(chip(host))
            .child(div().flex_1().min_w_0().truncate().child(cwd))
            .when_some(self.failure.clone(), |el, failure| {
                el.child(div().text_color(theme.danger).truncate().child(failure))
            })
            .child(format!("${cost:.4}"))
            .child(meter);
        let empty = self.history.items.is_empty();
        inside = inside
            .child(if empty {
                let greeting = skin.look.greets.then(|| {
                    let hour = jiff::Zoned::now().hour();
                    let words = say(
                        if hour < 12 {
                            "chat_greeting.morning"
                        } else if hour < 18 {
                            "chat_greeting.afternoon"
                        } else {
                            "chat_greeting.evening"
                        },
                        &[],
                    );
                    row()
                        .gap(px(14.))
                        .text_size(px(skin
                            .look
                            .welcome
                            .as_ref()
                            .map(|w| w.size)
                            .unwrap_or(40.)))
                        .when_some(skin.font("heading"), |el, f| el.font_family(f))
                        .children(
                            skin.welcome
                                .clone()
                                .map(|picture| img(picture).size(px(40.))),
                        )
                        .child(words)
                });
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(greeting)
                    .into_any_element()
            } else {
                transcript.into_any_element()
            })
            .child(
                column()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(10.))
                    .pt(px(4.))
                    .when(!gates.composer_hidden, |el| el.child(composer))
                    .child(status),
            );
        div().flex().flex_1().min_h_0().child(inside)
    }

    fn side_panel(
        &self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        let kind = skin.switcher();
        let mut switcher = row()
            .w_full()
            .justify_between()
            .px(px(6.))
            .pt(px(2.))
            .pb(px(4.));
        for (index, (page, key, path, built)) in PANELS.iter().enumerate() {
            let (page, built) = (*page, *built);
            let active = self.panel == page;
            let name = say(key, &[]);
            let words = || {
                column().items_center().line_height(relative(1.1)).children(
                    name.split_whitespace()
                        .map(|word| div().whitespace_nowrap().child(word.to_owned())),
                )
            };
            let face: AnyElement = match kind {
                Some("shelf") => {
                    let tag = skin.look.shelf.as_ref().unwrap();
                    column()
                        .items_center()
                        .children(skin.present(index).map(|p| {
                            img(p)
                                .h(px(if active { 50. } else { 46. }))
                                .mt(px(if active { 0. } else { 4. }))
                        }))
                        .child(
                            div()
                                .mt(px(3.))
                                .px(px(4.))
                                .rounded(px(3.))
                                .bg(hsla(tag.tag))
                                .border_1()
                                .border_color(hsla(tag.twine))
                                .text_color(hsla(tag.tag_ink).opacity(if active {
                                    1.
                                } else {
                                    0.75
                                }))
                                .when_some(skin.font("title"), |el, f| el.font_family(f))
                                .text_size(px(metrics.caption))
                                .child(words()),
                        )
                        .into_any_element()
                }
                Some("orbs") => {
                    let ink = skin
                        .look
                        .orbs
                        .as_ref()
                        .map(|o| hsla(o.ink))
                        .unwrap_or(theme.foreground);
                    column()
                        .items_center()
                        .gap(px(3.))
                        .child(skin.orb(active, icon(path).text_color(ink).into_any_element()))
                        .child(
                            div()
                                .text_size(px(metrics.caption * 0.8))
                                .text_color(ink)
                                .text_center()
                                .child(words()),
                        )
                        .into_any_element()
                }
                _ => column()
                    .items_center()
                    .gap(px(2.))
                    .px(px(4.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                    .child(icon(path).text_color(theme.foreground))
                    .child(
                        div()
                            .text_size(px(metrics.caption * 0.88))
                            .text_center()
                            .line_height(relative(1.1))
                            .child(words()),
                    )
                    .into_any_element(),
            };
            switcher = switcher.child(
                div()
                    .id(*key)
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(face)
                    .when(!built, |el| el.opacity(0.45))
                    .when(built, |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.panel = page;
                                cx.notify();
                            }))
                    }),
            );
        }
        let switcher = match kind {
            Some("shelf") => skin.shelf(switcher.pb(px(5.))).into_any_element(),
            Some("orbs") => {
                let bar = skin.look.blob.as_ref().map(|b| b.bar).unwrap();
                div()
                    .mx(px(4.))
                    .rounded(px(26.))
                    .py(px(4.))
                    .bg(gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(hsla(bar[0]), 0.),
                        gpui::linear_color_stop(hsla(bar[1]), 1.),
                    ))
                    .child(switcher)
                    .into_any_element()
            }
            _ => switcher.into_any_element(),
        };
        let empty = say("side_panel.no_processes", &[]);
        let commands = if self.panel == Panel::Processes {
            self.current()
                .and_then(|chat| chat.commands.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let pane = skin
            .look
            .glass
            .filter(|_| skin.scened())
            .map(|glass| glass.pane);
        let card_bg = match pane {
            Some(pane) => theme.list.opacity(pane),
            None => theme.list,
        };
        let mut list_box = column()
            .rounded(px(metrics.card + 4.))
            .border_1()
            .border_color(theme.border)
            .bg(card_bg)
            .when(
                skin.look.surface("toolCard") == Some("blob") || skin.look.blob.is_some(),
                |el| el.rounded(px(18.)),
            );
        if commands.is_empty() {
            list_box = list_box.child(
                div()
                    .py(px(20.))
                    .flex()
                    .justify_center()
                    .text_color(dim)
                    .child(empty),
            );
        }
        for command in commands {
            list_box = list_box.child(
                row()
                    .p(px(10.))
                    .gap(px(8.))
                    .child(icon("adwaita/utilities-terminal-symbolic.svg"))
                    .child(
                        div().min_w_0().truncate().child(
                            command
                                .what
                                .clone()
                                .unwrap_or_else(|| say("signal.running", &[])),
                        ),
                    ),
            );
        }
        // (as themeskin's .side-pages over a scene: the page on glass, edged, from under the switcher to the foot)
        let page = column()
            .flex_1()
            .min_h_0()
            .when_some(skin.look.glass.filter(|_| skin.scened()), |el, glass| {
                el.p(px(10.))
                    .border_1()
                    .border_color(hsla(glass.edge))
                    .bg(theme.list.opacity(glass.pane))
            })
            .child(list_box);
        column()
            .w(px(PANEL_WIDTH))
            .flex_shrink_0()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(8.))
            .child(switcher)
            .child(page)
    }
}

/// Adw.Clamp's size for its child given `width`: all of it up to `tighten`, then eased (cubic, out) up to `max`,
/// reached at four times the gap between them past `tighten`.
fn clamp_width(width: f32, max: f32, tighten: f32) -> f32 {
    let lower = tighten.min(max);
    let amplitude = max.max(lower) - lower;
    if width <= lower || amplitude <= 0. {
        return width.min(lower.max(max));
    }
    let progress = ((width - lower) / (4. * amplitude)).clamp(0., 1.);
    lower + amplitude * (1. - (1. - progress).powi(3))
}

fn tokens(count: f64) -> String {
    if count >= 1000. {
        format!("{}k", (count / 1000.).round() as i64)
    } else {
        format!("{count:.0}")
    }
}

fn filter_label(label: &str, count: usize) -> String {
    if count == 0 {
        label.to_owned()
    } else {
        format!("{label} ({count})")
    }
}

fn menu_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Button {
    flat(id)
        .label(label)
        .w_full()
        .justify_start()
        .when(selected, |button| button.selected(true))
}
