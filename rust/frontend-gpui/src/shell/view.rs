//! The window drawn: the header bar, the sessions sidebar, the chat (transcript, composer, status line) and the side
//! panel, in the Python app's layout (baudewindow.py, sessionsidebar.py, chatview.py, composerview.py, sidepanel.py)
//! and sizes (schema/tokens), dressed by the theme's skin where it has one.

use std::{collections::BTreeSet, rc::Rc};

use client_core::{
    copy::say,
    desktop::{self, ChatBlock, ChatSetting},
    wire::types::SessionState,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, img,
    list, prelude::FluentBuilder, px, relative, svg,
};
use gpui_component::{
    ActiveTheme, IconName, Selectable, Sizable, StyledExt, ThemeMode, TitleBar,
    button::{Button, ButtonVariants},
    input::Input,
    text::{TextView, TextViewStyle},
};

use super::{
    Menu, Page, Panel, Shell,
    skin::{Skin, hsla},
};

/// The side panel's pages: name, icon (sidepanel.py's).
const PANELS: &[(Panel, &str, &str)] = &[
    (
        Panel::Subagents,
        "Subagents",
        "adwaita/system-users-symbolic.svg",
    ),
    (
        Panel::Processes,
        "Processes",
        "adwaita/utilities-terminal-symbolic.svg",
    ),
    (
        Panel::SideQuestions,
        "Side questions",
        "adwaita/dialog-question-symbolic.svg",
    ),
    (
        Panel::Artifacts,
        "Artifacts",
        "adwaita/x-office-document-symbolic.svg",
    ),
    (Panel::Files, "Files", "adwaita/folder-symbolic.svg"),
    (
        Panel::Git,
        "Git",
        "adwaita/media-playlist-shuffle-symbolic.svg",
    ),
    (Panel::Signal, "Signal", "adwaita/insert-link-symbolic.svg"),
];

const SIDEBAR_WIDTH: f32 = 250.;
const PANEL_WIDTH: f32 = 362.;

/// Sizes from schema/tokens, read once per frame from the theme.
#[derive(Clone, Copy)]
struct Metrics {
    body: f32,
    caption: f32,
    mono: f32,
    bar: f32,
    chat_max: f32,
    chat_h: f32,
    message: f32,
    bubble: f32,
    card: f32,
    code: f32,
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
            mono: n("font.mono", 13.5),
            bar: n("gap.bar", 46.),
            chat_max: n("gap.chat-max", 860.),
            chat_h: n("gap.chat-h", 16.),
            message: n("gap.message", 8.),
            bubble: n("radius.bubble", 12.),
            card: n("radius.card", 8.),
            code: n("radius.code", 6.),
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
        let ui_font = skin
            .font("label")
            .or_else(|| skin.font("ui"))
            .unwrap_or(theme.font_family.clone());
        let header = self.header(&skin, metrics, cx);
        let sidebar = self.sidebar.then(|| self.sidebar_view(&skin, metrics, cx));
        let body = match self.page {
            Page::Chat => self.chat(&skin, metrics, window, cx).into_any_element(),
            Page::Inbox => page(&say("inbox.title", &[]).replace("inbox.title", "Inbox"), cx)
                .into_any_element(),
            Page::Meta => page("Meta", cx).into_any_element(),
            Page::Shared => page("Shared", cx).into_any_element(),
        };
        let panel = (self.view.side_panel_open && self.page == Page::Chat)
            .then(|| self.side_panel(&skin, metrics, cx));
        let menu = self.menu.map(|menu| self.menu_view(menu, cx));
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .when(!scened, |el| el.bg(theme.background))
            .text_color(theme.foreground)
            .font_family(ui_font)
            .text_size(px(metrics.body))
            .children(skin.backdrop())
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
            .children(menu)
    }
}

impl Shell {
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
            .or_else(|| self.frame.models.0.clone())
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
            .unwrap_or("New session")
            .to_owned();
        let title: String = if title.chars().count() > 48 {
            title.chars().take(47).chain(['…']).collect()
        } else {
            title
        };
        let model_value = self.model_value();
        let models = &self.frame.models.1;
        let selected = models.iter().find(|m| {
            model_value
                .as_deref()
                .is_some_and(|v| m.value.eq_ignore_ascii_case(v))
        });
        let model_name = selected
            .map(|m| m.label.clone())
            .or(model_value.clone())
            .unwrap_or_default();
        let effort = self
            .current()
            .and_then(|chat| chat.effort.clone().flatten())
            .or(self.draft_options.effort.clone())
            .or_else(|| selected.and_then(|m| m.default_effort.clone()));
        let modes = desktop::permission_modes(model_value.as_deref());
        let mode = self
            .current()
            .and_then(|chat| chat.mode.clone().flatten())
            .or(self.draft_options.mode.clone())
            .unwrap_or_else(|| {
                if modes.len() == 3 {
                    "default".into()
                } else {
                    "auto".into()
                }
            });
        let mode_label = modes
            .iter()
            .find(|(v, _)| *v == mode)
            .map(|(_, l)| *l)
            .unwrap_or("Mode");
        let fast = self
            .current()
            .map(|chat| chat.fast == Some(true))
            .unwrap_or(self.draft_options.fast);
        let has_efforts = selected.is_some_and(|m| !m.efforts.is_empty());
        let unhealthy = !self.frame.problems.is_empty();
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
                    .tooltip("Sessions sidebar (Ctrl+B)")
                    .when(self.sidebar, |b| b.bg(pressed))
                    .child(gpui_component::Icon::new(IconName::PanelLeft).text_color(ink))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar = !this.sidebar;
                        cx.notify();
                    })),
            )
            .child(
                flat("health-light")
                    .tooltip(if unhealthy {
                        "Something needs looking at"
                    } else {
                        "Everything's working"
                    })
                    .child(tinted(
                        if unhealthy {
                            "adwaita/dialog-warning-symbolic.svg"
                        } else {
                            "adwaita/document-open-recent-symbolic.svg"
                        },
                        if unhealthy { theme.warning } else { ink },
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Health, cx))),
            );
        let right = row()
            .gap(px(4.))
            .pr(px(4.))
            .when(selected.is_some_and(|m| m.fast) || fast, |el| {
                el.child(
                    flat("fast")
                        .tooltip("Fast mode")
                        .child(tinted(
                            "baude/baude-fast-symbolic.svg",
                            if fast { theme.warning } else { ink },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.setting(ChatSetting::Fast(!fast), cx)
                        })),
                )
            })
            .child(
                flat("model")
                    .tooltip("Model")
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
            )
            .child(
                dropdown(
                    "effort",
                    effort
                        .as_deref()
                        .map(desktop::effort_label)
                        .unwrap_or("Effort")
                        .to_owned(),
                    has_efforts,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if has_efforts {
                        this.toggle_menu(Menu::Effort, cx)
                    }
                })),
            )
            .child(
                dropdown("mode", mode_label.to_owned(), true)
                    .tooltip("Permission mode")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Mode, cx))),
            )
            .child(
                flat("signal")
                    .tooltip("Signal")
                    .child(tinted("adwaita/insert-link-symbolic.svg", theme.link)),
            )
            .child(
                flat("panel-toggle")
                    .tooltip("Side panel")
                    .when(self.view.side_panel_open, |b| b.bg(pressed))
                    .child(gpui_component::Icon::new(IconName::PanelRight).text_color(ink))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view.side_panel_open = !this.view.side_panel_open;
                        cx.notify();
                    })),
            )
            .child(
                flat("main-menu")
                    .tooltip("Main menu")
                    .child(gpui_component::Icon::new(IconName::Menu).text_color(ink))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Main, cx))),
            );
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
            .map(|h| {
                if h.local {
                    "local".to_owned()
                } else {
                    h.label.clone()
                }
            })
            .unwrap_or_else(|| "local".into());
        let inbox = if self.frame.waiting == 0 {
            "Inbox".to_owned()
        } else {
            format!("Inbox  {}", self.frame.waiting)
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
            .child(
                flat("hosts")
                    .child(
                        row()
                            .gap(px(4.))
                            .text_size(px(metrics.caption))
                            .child(filter_label("All hosts", self.view.sidebar_hosts.len()))
                            .child(tinted("adwaita/pan-down-symbolic.svg", dim)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Hosts, cx))),
            )
            .child(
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
            );
        let inbox_row = nav_row("inbox", "adwaita/mail-unread-symbolic.svg", inbox).on_click(
            cx.listener(|this, _, _, cx| {
                this.page = Page::Inbox;
                this.menu = None;
                cx.notify();
            }),
        );
        let inbox_row = if dressed {
            let foil = look.surface("inbox") == Some("foil");
            let dressed = skin.inbox_row(div().w_full().child(inbox_row));
            if foil {
                dressed.when_some(skin.font("title"), |el, f| {
                    el.font_family(f).text_size(px(metrics.body * 1.15))
                })
            } else {
                dressed
            }
        } else {
            div().child(inbox_row)
        };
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
                    .child(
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
                    ),
            )
            .child(
                nav_row(
                    "folder",
                    "adwaita/folder-open-symbolic.svg",
                    "Open folder".into(),
                )
                .on_click(cx.listener(|this, _, window, cx| this.folder_dialog(window, cx))),
            )
            .child(inbox_row)
            .child(
                row()
                    .id("meta")
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(gpui_component::Icon::new(IconName::Settings2).size_4())
                    .child("Meta")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Meta;
                        this.menu = None;
                        cx.notify();
                    })),
            )
            .child(
                nav_row(
                    "shared",
                    "adwaita/text-x-generic-symbolic.svg",
                    "Shared".into(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.page = Page::Shared;
                    this.menu = None;
                    cx.notify();
                })),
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
                        .child(group.name.clone()),
                )
                .when(group.folder.is_some(), |el| {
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
            for (chat, session) in &group.chats {
                let active =
                    self.page == Page::Chat && self.view.selected_chat.as_ref() == Some(chat);
                let title = desktop::chat_title(session).to_owned();
                let dot = match session.state {
                    Some(SessionState::Working) => Some(dim),
                    Some(SessionState::Waiting) => Some(theme.warning),
                    _ => None,
                };
                let item = chat.clone();
                let content = row()
                    .id(SharedString::from(format!("{}:{}", chat.host, chat.id)))
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .children(dot.map(|color| div().size(px(8.)).rounded_full().bg(color)))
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
                        .map(|h| format!("{}: {}", h.label, h.link))
                        .collect()
                } else {
                    self.frame.problems.clone()
                };
                for line in lines {
                    entries = entries.child(div().p(px(8.)).text_sm().child(line));
                }
            }
            Menu::Main => {
                for (mode, label) in [(ThemeMode::Light, "Light"), (ThemeMode::Dark, "Dark")] {
                    entries =
                        entries.child(menu_button(label, label, mode == theme.mode).on_click(
                            cx.listener(move |this, _, window, cx| {
                                gpui_component::Theme::change(mode, Some(window), cx);
                                this.menu = None;
                                cx.notify();
                            }),
                        ));
                }
                entries = entries.child(
                    menu_button("load-theme", "Load theme…", false)
                        .on_click(cx.listener(|this, _, window, cx| this.load_theme(window, cx))),
                );
                entries = entries.child(
                    menu_button("default-theme", "Baude's own look", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            if let Ok(theme) = baude_theme::Theme::from_files("Default", None, None)
                            {
                                this.set_theme(theme, window, cx);
                            }
                            this.menu = None;
                            cx.notify();
                        },
                    )),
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
                                        key.clone(),
                                        additive,
                                    ),
                                    _ => desktop::pick_filter(
                                        &mut this.view.sidebar_groups,
                                        key.clone(),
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
                        for model in self.frame.models.1.iter().filter(|m| {
                            m.label.to_lowercase().contains(&query)
                                || m.value.to_lowercase().contains(&query)
                        }) {
                            let picked = picked_model
                                .as_deref()
                                .is_some_and(|v| model.value.eq_ignore_ascii_case(v));
                            options.push((
                                model.value.clone(),
                                model.label.clone(),
                                picked,
                                ChatSetting::Model(model.value.clone()),
                            ));
                        }
                    }
                    Menu::Effort => {
                        if let Some(model) = self
                            .frame
                            .models
                            .1
                            .iter()
                            .find(|m| picked_model.as_deref() == Some(m.value.as_str()))
                        {
                            let effort = self
                                .current()
                                .and_then(|chat| chat.effort.clone().flatten())
                                .or(self.draft_options.effort.clone())
                                .or(model.default_effort.clone());
                            for level in &model.efforts {
                                options.push((
                                    level.clone(),
                                    desktop::effort_label(level).to_owned(),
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
                            desktop::permission_modes(picked_model.as_deref())
                                .iter()
                                .map(|(value, label)| {
                                    (
                                        value.to_string(),
                                        label.to_string(),
                                        mode.as_deref() == Some(*value),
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
        let (top, left, right, width) = match menu {
            Menu::Health => (44., Some(42.), None, 320.),
            Menu::Main => (44., None, Some(8.), 220.),
            Menu::Model => (44., None, Some(260.), 290.),
            Menu::Effort => (44., None, Some(170.), 200.),
            Menu::Mode => (44., None, Some(110.), 215.),
            Menu::Host => (80., Some(120.), None, 194.),
            Menu::Hosts => (300., Some(8.), None, 224.),
            Menu::Groups => (300., Some(90.), None, 224.),
        };
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .id("dismiss-menu")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    })),
            )
            .child(
                column()
                    .absolute()
                    .top(px(top))
                    .w(px(width))
                    .when_some(left, |el, x| el.left(px(x)))
                    .when_some(right, |el, x| el.right(px(x)))
                    .p_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .shadow_md()
                    .occlude()
                    .child(entries),
            )
    }

    fn chat(
        &self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let history = Rc::clone(&self.history);
        let entity = cx.entity().downgrade();
        let disclosed = self.disclosed.clone();
        let dark = theme.mode.is_dark();
        let transcript = list(self.list.clone(), move |index, window, cx| {
            transcript_item(
                &history.blocks[index],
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
        let pane = skin
            .look
            .glass
            .filter(|_| skin.scened())
            .map(|glass| glass.pane);
        let mut inside = column()
            .flex_1()
            .rounded(px(4.))
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .bg(match pane {
                Some(pane) => theme.list.opacity(pane),
                None => theme.list,
            });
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
                .tooltip("Send (Enter)")
                .child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
        };
        let composer = row()
            .items_end()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(6.))
            .py(px(5.))
            .rounded(px(metrics.composer))
            .border_1()
            .border_color(theme.input)
            .bg(theme.list)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pb(px(2.))
                    .child(Input::new(&self.composer).appearance(false)),
            )
            .child(
                flat("attach")
                    .tooltip("Attach files")
                    .child(gpui_component::Icon::new(IconName::Plus).text_color(theme.foreground)),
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
            .map(|h| {
                if h.local {
                    "local".to_owned()
                } else {
                    h.label.clone()
                }
            })
            .unwrap_or_else(|| "local".into());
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
        let meter_text = format!(
            "{} / {}",
            used.map(tokens).unwrap_or_else(|| "—".into()),
            tokens(max)
        );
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
                    let hour = chrono_hour();
                    let words = if hour < 12 {
                        "Good morning"
                    } else if hour < 18 {
                        "Good afternoon"
                    } else {
                        "Good evening"
                    };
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
        for (index, (page, name, path)) in PANELS.iter().enumerate() {
            let page = *page;
            let active = self.panel == page;
            let short: String = if name.chars().count() > 7 && kind.is_none() {
                name.chars().take(5).chain(['…']).collect()
            } else {
                name.to_string()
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
                                .mt(px(-6.))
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
                                .child(short.clone()),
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
                        .child(skin.orb(active, icon(path).into_any_element()))
                        .child(
                            div()
                                .text_size(px(metrics.caption * 0.8))
                                .text_color(ink)
                                .child(short.clone()),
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
                            .child(short.clone()),
                    )
                    .into_any_element(),
            };
            switcher = switcher.child(
                div()
                    .id(*name)
                    .cursor_pointer()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .child(face)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = page;
                        cx.notify();
                    })),
            );
        }
        let switcher = match kind {
            Some("shelf") => skin.shelf(switcher.pb(px(14.))).into_any_element(),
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
        let empty = match self.panel {
            Panel::Subagents => "No subagents",
            Panel::Processes => "No background processes",
            Panel::SideQuestions => "No side questions",
            Panel::Artifacts => "No artifacts",
            Panel::Files => "No files",
            Panel::Git => "Not a git repository",
            Panel::Signal => "No names",
        };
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
                        div()
                            .min_w_0()
                            .truncate()
                            .child(command.what.clone().unwrap_or_else(|| "Running".into())),
                    ),
            );
        }
        column()
            .w(px(PANEL_WIDTH))
            .flex_shrink_0()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(8.))
            .child(switcher)
            .child(list_box)
    }
}

fn tokens(count: f64) -> String {
    if count >= 1000. {
        format!("{}k", (count / 1000.).round() as i64)
    } else {
        format!("{count:.0}")
    }
}

/// The hour of the day here, for the greeting.
fn chrono_hour() -> u32 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    ((now / 3600) % 24) as u32
}

fn filter_label(label: &str, count: usize) -> String {
    if count == 0 {
        label.to_owned()
    } else {
        format!("{label} ({count})")
    }
}

fn page(title: &str, cx: &App) -> Div {
    column()
        .flex_1()
        .p(px(20.))
        .gap(px(16.))
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().list)
        .child(div().text_xl().font_semibold().child(title.to_owned()))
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
        let mono = theme.mono_font_family.clone();
        let code_bg = theme.foreground.opacity(0.06);
        let dim = theme.muted_foreground;
        let mut style = TextViewStyle::default()
            .paragraph_gap(gpui::rems(0.35))
            .heading_font_size(move |level, _| {
                px(match level {
                    1 => 22.,
                    2 => 18.,
                    3 => 16.,
                    _ => 15.,
                })
            });
        style.is_dark = dark;
        if dark {
            style.highlight_theme =
                gpui_component::highlighter::HighlightTheme::default_dark().clone();
        }
        let mut refinement = gpui::StyleRefinement::default();
        refinement.background = Some(code_bg.into());
        TextView::markdown((id, index), text.to_owned(), window, cx)
            .selectable(true)
            .style(style.code_block(refinement))
            .code_block_actions(move |block, _, _| {
                row()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(dim)
                    .font_family(mono.clone())
                    .children(block.lang().map(|lang| div().child(lang)))
                    .child(icon("adwaita/edit-copy-symbolic.svg").text_color(dim))
            })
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
        ChatBlock::Tool(tool) => {
            let pill = |label: &'static str| {
                let shell = shell.clone();
                let open = disclosed.contains(&(index, label));
                div()
                    .id((label, index))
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
                            if !this.disclosed.remove(&(index, label)) {
                                this.disclosed.insert((index, label));
                            }
                            cx.notify();
                        });
                    })
            };
            let input_label = if tool.name == "Bash" {
                "Command"
            } else {
                "Input"
            };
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
                        .child(div().font_weight(FontWeight::BOLD).child(tool.name.clone()))
                        .when(!tool.description.is_empty(), |el| {
                            el.child(
                                div()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(tool.description.clone()),
                            )
                        })
                        .child(pill(input_label))
                        .when(tool.output.is_some(), |el| el.child(pill("Output"))),
                );
            if disclosed.contains(&(index, input_label)) {
                card = card.child(code_box(&tool.input, metrics, &theme));
            }
            if disclosed.contains(&(index, "Output"))
                && let Some(output) = &tool.output
            {
                card = card.child(code_box(output, metrics, &theme));
            }
            card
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

fn code_box(text: &str, metrics: Metrics, theme: &gpui_component::Theme) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("code:{}", text.len())))
        .max_h(px(320.))
        .overflow_y_scroll()
        .rounded(px(metrics.code))
        .bg(theme.foreground.opacity(0.06))
        .p(px(8.))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(metrics.mono))
        .child(text.to_owned())
}
