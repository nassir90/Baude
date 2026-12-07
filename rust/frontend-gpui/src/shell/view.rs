//! The window drawn: the header bar, the sessions sidebar, the chat (transcript, composer, status line) and the side
//! panel, in the Python app's layout (baudewindow.py, sessionsidebar.py, chatview.py, composerview.py, sidepanel.py)
//! and sizes (schema/tokens), dressed by the theme's skin where it has one.

use std::{collections::BTreeSet, rc::Rc};

use client_core::{
    chat::{self, ChatSetting},
    copy::say,
    desktop::{self, Dot},
    history::{self, ChatBlock},
    meshcard::{self, Mark, MeshCard},
    state::MainPage,
    wire::types::SessionState,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Corner, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, anchored, deferred, div, img, list, prelude::FluentBuilder, px, relative,
    svg,
};
use gpui_component::{
    ActiveTheme, IconName, Selectable, Sizable, ThemeMode, TitleBar,
    button::{Button, ButtonVariants},
    input::Input,
    text::{TextView, TextViewStyle},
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
pub(super) struct Metrics {
    pub(super) body: f32,
    pub(super) caption: f32,
    pub(super) mono: f32,
    pub(super) bar: f32,
    pub(super) chat_max: f32,
    pub(super) chat_tighten: f32,
    pub(super) chat_h: f32,
    pub(super) message: f32,
    pub(super) bubble: f32,
    pub(super) card: f32,
    pub(super) code: f32,
    pub(super) composer: f32,
}

impl Metrics {
    pub(super) fn of(theme: &baude_theme::Theme) -> Self {
        let n = |path, fallback| {
            theme
                .number(baude_theme::Mode::Light, path)
                .unwrap_or(fallback)
        };
        Self {
            body: n("font.body", 15.),
            caption: n("font.caption", 12.5),
            mono: n("font.mono", 13.5),
            bar: n("gap.bar", 46.),
            chat_max: n("gap.chat-max", 860.),
            chat_tighten: n("gap.chat-tighten", 600.),
            chat_h: n("gap.chat-h", 16.),
            message: n("gap.message", 8.),
            bubble: n("radius.bubble", 12.),
            card: n("radius.card", 8.),
            code: n("radius.code", 6.),
            composer: n("radius.composer", 12.),
        }
    }
}

pub(super) fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

pub(super) fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

pub(super) fn icon(path: &'static str) -> gpui::Svg {
    svg().path(path).size(px(16.)).flex_shrink_0()
}

pub(super) fn tinted(path: &'static str, color: Hsla) -> impl IntoElement {
    icon(path).text_color(color)
}

/// A flat header or sidebar button: an icon, a label, or both (pressed: the toggle's shade).
pub(super) fn flat(id: impl Into<gpui::ElementId>) -> Button {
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
        self.shared_seen(cx);
        let body = match self.view.main {
            MainPage::Chat => self.chat(&skin, metrics, window, cx).into_any_element(),
            MainPage::Inbox => self.inbox_view(&skin, metrics, window, cx),
            MainPage::Meta => self.meta_view(&skin, metrics, window, cx),
            MainPage::Shared => self.shared_view(&skin, metrics, window, cx),
            MainPage::Feedback => self.feedback_view(&skin, metrics, window, cx),
        };
        let meta_shell = self.metashell_view(&skin, metrics, window, cx);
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
                                .child(div().flex_1().min_h_0().flex().flex_col().child(body))
                                .child(meta_shell),
                        )
                        .children(panel),
                ),
            )
            .children(dismiss)
            .children(self.toast.as_ref().map(|(text, _)| {
                // (widgets.toast: a moment at the window's foot)
                div().absolute().bottom(px(24.)).left_0().right_0().flex().justify_center().child(
                    div()
                        .max_w(px(560.))
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(20.))
                        .bg(gpui::hsla(0., 0., 0.15, 0.95))
                        .text_color(gpui::white())
                        .shadow_lg()
                        .child(text.clone()),
                )
            }))
            .children(gpui_component::Root::render_dialog_layer(window, cx))
            // Ctrl+M: Meta shown, or the page it came from; Ctrl+/: Meta shell (Control on macOS too)
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let m = &e.keystroke.modifiers;
                if !m.control || m.alt || m.shift {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "m" => this.meta_toggle(window, cx),
                    "/" => this.meta_shell_toggle(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
    }
}

impl Shell {
    /// The Inbox's, Meta's and Shared's rows under Open folder (sessionsidebar.SessionSidebar's), each lit while its
    /// page is the main area's; the Inbox's with how many asks wait.
    fn page_rows(
        &self,
        theme: &gpui_component::Theme,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let waiting = self.network.read(client_core::inbox::waiting);
        [
            (
                MainPage::Inbox,
                "adwaita/mail-unread-symbolic.svg",
                "inbox.title",
                "inbox.tip",
            ),
            (
                MainPage::Meta,
                "baude/baude-meta-symbolic.svg",
                "meta_settings.title",
                "meta.row_tip",
            ),
            (
                MainPage::Shared,
                "adwaita/text-x-generic-symbolic.svg",
                "shared_docs.title",
                "shared_docs.row_tip",
            ),
        ]
        .into_iter()
        .map(|(page, path, title, tip)| {
            let lit = self.view.main == page;
            row()
                .id(SharedString::from(format!("page:{}", page.name())))
                .h(px(34.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(lit, |el| el.bg(theme.foreground.opacity(0.1)))
                .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                .tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(say(tip, &[])).build(window, cx)
                })
                .child(icon(path).text_color(theme.foreground))
                .child(div().flex_1().child(say(title, &[])))
                .when(page == MainPage::Inbox && waiting > 0, |el| {
                    el.child(
                        div()
                            .text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground)
                            .child(waiting.to_string()),
                    )
                    // (the asks' dot beside their count, as a waiting chat's)
                    .child(div().mr(px(4.)).size(px(8.)).rounded_full().bg(theme.warning))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.show_main(page, cx)))
                .into_any_element()
        })
        .collect()
    }
}

/// A button with its menu hanging under it when open: from its left edge, or (right) its right edge.
pub(super) fn hang(trigger: impl IntoElement, menu: Option<AnyElement>, right: bool) -> Div {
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
        let home = self.history.blocks.is_empty();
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
        // (a page other than a chat: its own title, and none of a chat's controls)
        let chat_page = self.view.main == MainPage::Chat;
        let title = match self.view.main {
            MainPage::Chat => self
                .current()
                .map(desktop::chat_title)
                .unwrap_or_else(|| say("sidebar.new_session", &[])),
            MainPage::Feedback => self.feedback_title(),
            MainPage::Meta => say("meta_settings.title", &[]),
            MainPage::Shared => say("shared_docs.title", &[]),
            MainPage::Inbox => say("inbox.title", &[]),
        };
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
            .when(chat_page && (selected.is_some_and(|m| m.fast) || fast), |el| {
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
            .when(chat_page, |el| el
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
            )))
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
            .children(self.page_rows(&theme, metrics, cx))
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
                // (Meta's changes not yet kept, marked as it marks them; lit under the card the pointer's over)
                let note = self.meta.notes.get(&chat.id).filter(|n| !n.is_empty()).cloned();
                // (metalook.mark_rgba: its colour, brighter while lit)
                let lit = self.meta.lit.contains(&chat.id);
                let mark = self.meta.marks.get(&chat.id).map(|how| {
                    let key = if lit { ("diff.lit-alpha", 0.6) } else { ("diff.mark-alpha", 0.28) };
                    let alpha = super::meta::number(&self.package, key.0, key.1);
                    match how.as_str() {
                        "highlight" => theme.primary.opacity(alpha),
                        how => super::meta::diff(&self.package, theme.mode.is_dark(), how, alpha),
                    }
                });
                let item = chat.clone();
                let content = row()
                    .id(SharedString::from(format!("{}:{}", chat.host, chat.id)))
                    .gap(px(8.))
                    .pl(indent)
                    .map(|el| match mark {
                        // (metalook.mark_row: the name highlighted behind its text only, its note after it)
                        Some(color) => {
                            el.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .px(px(1.))
                                    .bg(color)
                                    .child(title.clone()),
                            )
                        }
                        None => el.child(div().flex_1().min_w_0().truncate().child(title.clone())),
                    })
                    .children(dot.map(|color| div().size(px(8.)).rounded_full().bg(color)))
                    .children(note.map(|n| {
                        div().max_w(px(90.)).truncate().text_size(px(metrics.caption * 0.9)).opacity(0.75).child(n)
                    }))
                    .when(mark.is_some(), |el| el.child(div().flex_1()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_chat(item.clone(), window, cx)
                    }));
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
                        .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                        .child(content.w_full().px(px(1.)))
                });
            }
        }
        column()
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .child(head)
            .child(rows)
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
                    self.frame
                        .all_groups
                        .iter()
                        .map(|g| (g.clone(), g.clone()))
                        .collect()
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
                    entries = entries.child(
                        menu_button(SharedString::from(key.clone()), label, picked).on_click(
                            cx.listener(move |this, event: &ClickEvent, _, cx| {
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
                                if !additive {
                                    this.menu = None;
                                }
                                this.refresh(cx);
                            }),
                        ),
                    );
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
        let meshes: Rc<Vec<Option<MeshCard>>> = Rc::new(
            self.network
                .read(|app| meshcard::cards(&history.blocks, self.view.selected_chat.as_ref(), app)),
        );
        let entity = cx.entity().downgrade();
        let disclosed = self.disclosed.clone();
        let dark = theme.mode.is_dark();
        let transcript = list(self.list.clone(), move |index, window, cx| {
            transcript_item(
                &history.blocks[index],
                meshes.get(index).and_then(Option::as_ref),
                index,
                &disclosed,
                &entity,
                metrics,
                dark,
                window,
                cx,
            )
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
        let home = glass.is_some() && self.history.blocks.is_empty();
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
        let line = row()
            .items_end()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(6.))
            .py(px(3.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pb(px(2.))
                    .child(Input::new(&self.composer).appearance(false)),
            )
            .child(send);
        // (its reply bar over its text while what's written answers one of the chat's asks)
        let replying = self.reply_ask.as_ref().and_then(|key| self.network.read(|app| client_core::inbox::in_chat(app, key)));
        let composer = column()
            .rounded(px(metrics.composer))
            .border_1()
            .map(|el| match glass.filter(|_| home) {
                Some(glass) => el.border_color(hsla(glass.edge)).bg(hsla(glass.fill)),
                None => el.border_color(theme.input).bg(theme.list),
            })
            .when_some(replying, |el, item| {
                el.child(
                    row()
                        .gap(px(6.))
                        .pl(px(8.))
                        .pr(px(4.))
                        .pt(px(3.))
                        .text_size(px(metrics.caption))
                        .child(icon("adwaita/mail-reply-sender-symbolic.svg").opacity(0.55))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .opacity(0.82)
                                .font_weight(FontWeight::MEDIUM)
                                .child(item.tab_title()),
                        )
                        .child(
                            flat("reply-off")
                                .tooltip(say("inbox.reply_off", &[]))
                                .child(tinted("adwaita/window-close-symbolic.svg", theme.foreground.opacity(0.55)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reply_ask = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(line);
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
        let empty = self.history.blocks.is_empty();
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
                    .child(composer)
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
pub(super) fn clamp_width(width: f32, max: f32, tighten: f32) -> f32 {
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

#[allow(clippy::too_many_arguments)]
fn transcript_item(
    item: &ChatBlock,
    mesh: Option<&MeshCard>,
    index: usize,
    disclosed: &BTreeSet<(usize, &'static str)>,
    shell: &gpui::WeakEntity<Shell>,
    metrics: Metrics,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let markdown = |id: &'static str, text: &str, window: &mut Window, cx: &mut App| {
        markdown_view((id, index), text, dark, window, cx)
    };
    let item = match item {
        ChatBlock::User(text) => row().justify_end().child(
            div()
                .max_w(relative(0.86))
                .rounded(px(metrics.bubble))
                .bg(theme.primary.opacity(0.15))
                .px(px(12.))
                .py(px(8.))
                .child(markdown("user", text, window, cx)),
        ),
        ChatBlock::Reply(text) => column().child(markdown("reply", text, window, cx)),
        ChatBlock::Thinking(text) => column()
            .opacity(0.62)
            .child(markdown("thinking", text, window, cx)),
        ChatBlock::Tool(tool)
            if client_core::inbox::ASKS_PERSON.contains(&tool.name.as_str())
                && let Some(key) = asked_in(tool, shell, cx)
                && let Some(card) = shell
                    .update(cx, |this, cx| this.ask_in_chat(&key, metrics, window, cx))
                    .ok()
                    .flatten() =>
        {
            column().child(card)
        }
        ChatBlock::Tool(tool) if mesh.is_some() => {
            mesh_item(tool, mesh.unwrap(), index, shell, metrics, &theme, &markdown, window, cx)
        }
        ChatBlock::Tool(tool) => {
            let pill = |key: &'static str| {
                let shell = shell.clone();
                let open = disclosed.contains(&(index, key));
                let label = say(key, &[]);
                div()
                    .id((key, index))
                    .px(px(7.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .text_size(px(metrics.body * 0.85 * 0.9))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .bg(theme.foreground.opacity(if open { 0.18 } else { 0.1 }))
                    .child(label)
                    .on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |this, cx| {
                            if !this.disclosed.remove(&(index, key)) {
                                this.disclosed.insert((index, key));
                            }
                            cx.notify();
                        });
                    })
            };
            let input_label = history::input_key(&tool.name);
            let mut card = column()
                .gap(px(4.))
                .px(px(10.))
                .py(px(6.))
                .border_1()
                .border_color(if tool.failed {
                    theme.danger
                } else {
                    theme.border
                })
                .rounded(px(metrics.card))
                .child(
                    row()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .child(history::tool_label(&tool.name)),
                        )
                        .when(!tool.description.is_empty(), |el| {
                            el.child(
                                div()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(tool.description.clone()),
                            )
                        })
                        .child(pill(input_label))
                        .when(tool.output.is_some(), |el| el.child(pill("meta.output"))),
                );
            if disclosed.contains(&(index, input_label)) {
                card = card.child(code_box(&tool.body, metrics, &theme));
            }
            if disclosed.contains(&(index, "meta.output"))
                && let Some(output) = &tool.output
            {
                card = card.child(code_box(output, metrics, &theme));
            }
            // (its ask, once seen here, answered: out of the Inbox)
            let answered = client_core::inbox::ASKS_PERSON.contains(&tool.name.as_str())
                && asked_in(tool, shell, cx)
                    .is_some_and(|key| shell.upgrade().is_some_and(|s| s.read(cx).asks_seen.contains(&key)));
            if answered {
                column()
                    .gap(px(6.))
                    .child(card)
                    .child(div().text_color(theme.muted_foreground).child(say("inbox.answered_in_chat", &[])))
            } else {
                card
            }
        }
    };
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(px(metrics.chat_h))
        .py(px(metrics.message / 2.))
        .child(div().w_full().max_w(px(metrics.chat_max)).child(item))
        .into_any_element()
}

/// The ask a chat's ask_user or revise_ask call made, on the open chat's host.
fn asked_in(tool: &history::ToolCall, shell: &gpui::WeakEntity<Shell>, cx: &App) -> Option<client_core::state::HostItem> {
    let id = tool.output.as_deref().filter(|_| !tool.failed).and_then(client_core::inbox::ask_made)?;
    let host = shell.upgrade()?.read(cx).view.selected_chat.as_ref()?.host.clone();
    Some(client_core::state::HostItem { host, id })
}

/// A call of the mesh's tools (windowremote.MeshCard): start_session's line as a subagent's row, [mark] its title over
/// its host and model, ›, the whole line opening that chat; message_chat's a bubble "to" that chat, at the left. What
/// the chat said back under it, in a bubble of its own.
#[allow(clippy::too_many_arguments)]
fn mesh_item(
    tool: &history::ToolCall,
    card: &MeshCard,
    index: usize,
    shell: &gpui::WeakEntity<Shell>,
    metrics: Metrics,
    theme: &gpui_component::Theme,
    markdown: &dyn Fn(&'static str, &str, &mut Window, &mut App) -> TextView,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let open = {
        let (shell, card) = (shell.clone(), card.clone());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |this, cx| match &card.chat {
                Some(chat) => this.open_chat(chat.clone(), window, cx),
                None => this.toast(&format!("{}: its chat isn't listed here yet", card.title), cx),
            });
        }
    };
    let border = match card.mark {
        Mark::Error => theme.danger,
        _ => theme.border,
    };
    let mut outer = column();
    if card.starts {
        let mark: AnyElement = match card.mark {
            Mark::Running => gpui_component::spinner::Spinner::new().small().into_any_element(),
            Mark::Done => icon("adwaita/object-select-symbolic.svg").into_any_element(),
            Mark::Error => tinted("adwaita/window-close-symbolic.svg", theme.danger).into_any_element(),
        };
        let prompt_open = {
            let shell = shell.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                let _ = shell.update(cx, |this, cx| {
                    if !this.disclosed.remove(&(index, "mesh.prompt")) {
                        this.disclosed.insert((index, "mesh.prompt"));
                    }
                    cx.notify();
                });
            }
        };
        let shown = card.openable;
        let head = row()
            .id(("mesh-head", index))
            .gap(px(10.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(metrics.card - 1.))
            .child(mark)
            .child(
                column()
                    .flex_1()
                    .child(div().truncate().font_weight(FontWeight::BOLD).child(card.title.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(metrics.body * 0.85))
                            .text_color(theme.muted_foreground)
                            .child(card.line.clone()),
                    ),
            )
            .child(
                div()
                    .id(("mesh-prompt", index))
                    .px(px(7.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .text_size(px(metrics.body * 0.85 * 0.9))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .bg(theme.foreground.opacity(0.1))
                    .child("Prompt")
                    .on_click(move |e, w, cx| {
                        cx.stop_propagation();
                        prompt_open(e, w, cx)
                    }),
            )
            .when(shown, |el| {
                el.child(icon("adwaita/go-next-symbolic.svg").opacity(0.75))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                    .on_click(open.clone())
            });
        let mut frame = column().border_1().border_color(border).rounded(px(metrics.card)).child(head);
        if shell.upgrade().is_some_and(|s| s.read(cx).disclosed.contains(&(index, "mesh.prompt"))) {
            let prompt = tool.input["prompt"].as_str().unwrap_or("").to_owned();
            frame = frame.child(div().px(px(10.)).pb(px(8.)).child(markdown("mesh-prompt", &prompt, window, cx)));
        }
        outer = outer.child(frame);
    } else {
        let who = row()
            .id(("mesh-to", index))
            .text_size(px(metrics.body * 0.85))
            .text_color(theme.foreground.opacity(0.6))
            .cursor_pointer()
            .child(card.to.clone())
            .on_click(open.clone());
        outer = outer.child(
            row().child(
                column()
                    .gap(px(6.))
                    .max_w(relative(0.86))
                    .rounded(px(metrics.bubble))
                    .bg(theme.foreground.opacity(0.07))
                    .px(px(12.))
                    .py(px(8.))
                    .child(who)
                    .child(markdown("mesh-said", &card.said, window, cx)),
            ),
        );
        if let Some(why) = &card.failure {
            outer = outer.child(
                div().pl(px(4.)).text_size(px(metrics.body * 0.85)).text_color(theme.danger).child(why.clone()),
            );
        }
    }
    if let Some(said) = &card.answer {
        outer = outer.child(
            column()
                .mt(px(6.))
                .gap(px(4.))
                .rounded(px(metrics.bubble))
                .bg(theme.secondary)
                .px(px(12.))
                .py(px(8.))
                .when(card.partial, |el| el.child(div().opacity(0.6).child("What it had said so far")))
                .child(markdown("mesh-answer", said, window, cx)),
        );
    }
    outer
}

pub(super) fn code_box(text: &str, metrics: Metrics, theme: &gpui_component::Theme) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("code:{:x}", fxhash(text))))
        .max_h(px(320.))
        .overflow_y_scroll()
        .rounded(px(metrics.code))
        .bg(theme.foreground.opacity(0.06))
        .p(px(8.))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(metrics.mono))
        .child(text.to_owned())
}

/// A short id for a piece of text (element ids for code boxes and their copy buttons).
/// Text as Markdown, as the chat draws it (its code blocks with their language and a copy button).
/// A list's items as lines of one paragraph, each with its marker (Python's: • at the top level, ◦ one in, alternating;
/// an ordered one's number), indented by depth: gpui-component's TextView draws a list of more than one item with its
/// markers and none of their words. Fenced code left as it is.
fn flat_lists(text: &str) -> String {
    let mut out: Vec<String> = vec![];
    let mut fenced = false;
    let mut in_list = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        }
        let indent = line.len() - trimmed.len();
        let item = (!fenced).then(|| {
            let (marker, rest) = trimmed.split_once(' ')?;
            let ordered = marker.len() > 1
                && marker[..marker.len() - 1].bytes().all(|b| b.is_ascii_digit())
                && marker.ends_with(['.', ')']);
            (matches!(marker, "-" | "*" | "+") || ordered).then(|| (marker, rest.trim_start(), ordered))
        });
        match item.flatten() {
            Some((marker, rest, ordered)) => {
                let depth = indent / 2;
                let mark = if ordered {
                    format!("{}\\{}", &marker[..marker.len() - 1], &marker[marker.len() - 1..])
                } else if depth % 2 == 0 {
                    "•".to_owned()
                } else {
                    "◦".to_owned()
                };
                if in_list && let Some(last) = out.last_mut() {
                    last.push('\\'); // (a hard break: the next item on a line of its own)
                } else if !in_list && out.last().is_some_and(|l| !l.trim().is_empty()) {
                    out.push(String::new()); // (its own paragraph, not the end of the one before)
                }
                out.push(format!("{}{mark} {rest}", "\u{2003}".repeat(depth)));
                in_list = true;
            }
            None if in_list && !line.trim().is_empty() && indent > 0 => {
                // (an item's words carried on to a line of their own)
                if let Some(last) = out.last_mut() {
                    last.push(' ');
                    last.push_str(trimmed);
                }
            }
            None => {
                if in_list && !line.trim().is_empty() {
                    out.push(String::new());
                }
                in_list = false;
                out.push(line.to_owned());
            }
        }
    }
    let mut flat = out.join("\n");
    if text.ends_with('\n') {
        flat.push('\n');
    }
    flat
}

/// A heading whose words start with a # ("### #128 Add…") kept whole: escaped, as the markdown parser drops it.
fn heading_hashes(text: &str) -> String {
    if !text.contains("# #") {
        return text.to_owned();
    }
    text.split_inclusive('\n')
        .map(|line| {
            let marks = line.len() - line.trim_start_matches('#').len();
            match line[marks..].strip_prefix(' ') {
                Some(rest) if (1..=6).contains(&marks) && rest.starts_with('#') => {
                    format!("{} \\{rest}", &line[..marks])
                }
                _ => line.to_owned(),
            }
        })
        .collect()
}

pub(super) fn markdown_view(
    id: impl Into<gpui::ElementId>,
    text: &str,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    let theme = cx.theme().clone();
    let mono = theme.mono_font_family.clone();
    let code_bg = theme.foreground.opacity(0.06);
    let dim = theme.muted_foreground;
    let mut style = TextViewStyle::default()
        .paragraph_gap(gpui::rems(0.35))
        // (as the Python view sizes them, .md-h1 and .md-h2: the text's size from ### on, bold)
        .heading_font_size(move |level, base| {
            base * match level {
                1 => 1.44,
                2 => 1.2,
                _ => 1.,
            }
        });
    style.is_dark = dark;
    if dark {
        style.highlight_theme = gpui_component::highlighter::HighlightTheme::default_dark().clone();
    }
    let mut refinement = gpui::StyleRefinement::default();
    refinement.background = Some(code_bg.into());
    TextView::markdown(id, flat_lists(&heading_hashes(text)), window, cx)
        .selectable(true)
        .style(style.code_block(refinement))
        .code_block_actions(move |block, _, _| {
            let code = block.code();
            let id = SharedString::from(format!("copy:{:x}", fxhash(&code)));
            row()
                .gap(px(6.))
                .text_size(px(11.))
                .text_color(dim)
                .font_family(mono.clone())
                .children(block.lang().map(|lang| div().child(lang)))
                .child(
                    div()
                        .id(id)
                        .cursor_pointer()
                        .child(icon("adwaita/edit-copy-symbolic.svg").text_color(dim))
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.to_string()))
                        }),
                )
        })
}

/// A picture of one colour, as PNG bytes (a scene's attachment: scenelib.png_bytes).
pub(super) fn png_bytes(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
    let mut out = std::io::Cursor::new(Vec::new());
    let _ = picture.write_to(&mut out, image::ImageFormat::Png);
    out.into_inner()
}

pub(super) fn fxhash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod list_tests {
    use super::flat_lists;

    #[test]
    fn lists_flattened() {
        let text = "Routes:\n- `/` new\n- `/cart` free\n  over £30\n  - inner\n1. one\n\nAfter\n```\n- kept\n```\n";
        assert_eq!(
            flat_lists(text),
            "Routes:\n\n• `/` new\\\n• `/cart` free over £30\\\n\u{2003}◦ inner\\\n1\\. one\n\nAfter\n```\n- kept\n```\n"
        );
    }
}
