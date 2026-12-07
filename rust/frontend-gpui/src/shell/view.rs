//! The window drawn: the header bar, the sessions sidebar, the chat (transcript, composer, status line) and the side
//! panel, in the Python app's layout (baudewindow.py, sessionsidebar.py, chatview.py, composerview.py, sidepanel.py)
//! and sizes (schema/tokens), dressed by the theme's skin where it has one.

use std::{collections::BTreeSet, rc::Rc};

use client_core::{
    chat::{self, ChatSetting},
    copy::say,
    desktop::{self, Dot},
    history::{self, ChatBlock},
    state::SidebarGroupBy,
    wire::types::SessionState,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Corner, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, anchored, deferred, div, img, list, prelude::FluentBuilder, px, relative,
    svg,
};
use client_core::hosts::{AddHost, HostAction, deactivated_note};
use gpui_component::{
    ActiveTheme, Disableable, IconName, Selectable, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    input::Input,
    text::{TextView, TextViewStyle},
};

use super::{
    Menu, Panel, Shell,
    skin::{Skin, hsla},
};
use baude_theme::stylesheet::Node;

/// Baude's frame and the boxes in it, as the package's CSS names them (GTK's nodes and classes in the Python app).
const FRAME: Node = Node::new("box", &["baude-frame"]);
const SIDEBAR: Node = Node::new("box", &["baude-sidebar"]);
const INSIDE: Node = Node::new("box", &["baude-inside"]);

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
    mono: f32,
    bar: f32,
    chat_max: f32,
    chat_tighten: f32,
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

fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

pub(super) fn icon_of(path: &'static str) -> gpui::Svg {
    icon(path)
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
        if let Some(path) = self.scene_path.take() {
            self.area_ready(path, window, cx);
        }
        let overlays = self.area_overlays(window, cx);
        let capture = self.capture_pending.then(|| {
            let look = super::prefs_kit::Look::of(cx);
            self.capture_bar(look, cx)
        });
        if self.menu == Some(Menu::Main) {
            let entries = self.main_menu_entries(window, cx);
            *self.main_entries.borrow_mut() = Some(entries);
        }
        let theme = cx.theme().clone();
        // (what went wrong, kept for the health light's Recent)
        if let Some(failure) = self.failure.clone()
            && self.notices.recent().first().is_none_or(|n| n.words != failure)
        {
            self.notices.push(failure, None);
        }
        let skin = self.skin.clone();
        skin.set_dark(theme.mode.is_dark());
        let metrics = Metrics::of(&self.package);
        let scened = skin.scened();
        // (a theme's ui font; its label font is only for the presents' tags)
        let ui_font = skin.font("ui").unwrap_or(theme.font_family.clone());
        let header = self.header(&skin, metrics, cx);
        let sidebar = self.sidebar.then(|| self.sidebar_view(&skin, metrics, cx));
        self.show_scene(metrics, window);
        let body = self.chat(&skin, metrics, window, cx);
        let panel = self
            .view
            .side_panel_open
            .then(|| self.side_panel(&skin, metrics, cx));
        // (a click outside an open menu closes it; the menu itself hangs from its button)
        let over = self.views.open.filter(|_| self.views.out.is_none()).map(|which| self.views_view(which, window, cx));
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
                // (the pointer over it, where nothing of the window's own is, picks its presents: Shell::scene_at)
                Some(frame) => Some(
                    div()
                        .id("scene")
                        .absolute()
                        .inset_0()
                        .when(self.scene_hovered.is_some(), |el| el.cursor_pointer())
                        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, _| {
                            this.scene_pointer(event.position)
                        }))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _, _| {
                                this.scene_press(event.position)
                            }),
                        )
                        .on_mouse_up(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.scene_release()),
                        )
                        // (let go over the window's own: the string's dropped all the same)
                        .on_mouse_up_out(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.scene_release()),
                        )
                        .child(img(frame).size_full().object_fit(gpui::ObjectFit::Fill)),
                ),
                None => skin.backdrop().map(|el| el.id("scene")),
            })
            .child(
                column()
                    .absolute()
                    .inset_0()
                    .child(header)
                    .child(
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
                    )
                    .children(capture),
            )
            .children(dismiss)
            .children(over)
            .children(overlays)
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_send_feedback))
            .on_action(cx.listener(Self::on_maximise))
            .key_context("BaudeShell")
            .on_action(
                cx.listener(|this, _: &super::main_menu::DialogTab, window, cx| {
                    this.dialog_tab(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &super::main_menu::DialogTabBack, window, cx| {
                    this.dialog_tab(false, window, cx)
                }),
            )
            // (Esc leaves what's open over the window, as a libadwaita dialog's close does)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && !this.area.overlays.is_empty() {
                    this.close_overlay(cx);
                }
            }))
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
                    // (over the scene: what's under it isn't the scene's to pick: themescene._empty_at)
                    .child(div().id("hung-menu").occlude().child(menu)),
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
        self.scene_open = None;
        if home {
            // (the composer and its status line, at the stage's foot)
            let composer = rect(
                stage.x + 10.,
                stage.y + stage.height - 74.,
                stage.width - 20.,
                74.,
            );
            self.scene_open = Some((stage, composer));
            let composer = rect(composer.x, composer.y, composer.width, 46.);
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
    /// A new chat's mode, not the last one's (windowdrafts.default_mode): Codex's manual, else auto.
    pub(super) fn new_mode(&self) -> String {
        let model = self.model_value();
        if chat::permission_modes(model.as_deref()).len() == 3 {
            "default".into()
        } else {
            "auto".into()
        }
    }

    /// The chat's mode as its header shows it: its own, the draft's choice, else a new chat's.
    pub(super) fn chat_mode(&self) -> String {
        self.current()
            .and_then(|chat| chat.mode.clone().flatten())
            .or(self.draft_options.mode.clone())
            .unwrap_or_else(|| self.new_mode())
    }

    /// The effort picked for the chat (its own, else the draft's), while its model has levels; None: claude's own.
    pub(super) fn chat_effort(&self) -> Option<String> {
        let model = self.model_value();
        let levels = self.frame.models.find(model.as_deref())
            .is_some_and(|m| !m.efforts.is_empty());
        levels
            .then(|| {
                self.current()
                    .and_then(|chat| chat.effort.clone().flatten())
                    .or(self.draft_options.effort.clone())
            })
            .flatten()
    }

    pub(super) fn model_value(&self) -> Option<String> {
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
        let header_css = skin.css(&[FRAME, Node::new("headerbar", &[])]);
        // (over a scene the skin's header ink, as themeskin's CSS is over the package's; else the package's)
        let ink = if skin.scened() {
            skin.header_ink()
                .or(header_css.color.map(hsla))
                .unwrap_or(theme.foreground)
        } else {
            header_css.color.map(hsla).unwrap_or(theme.foreground)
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
        let mode = self.chat_mode();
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
        let light = client_core::health::light(&self.frame.health);
        let unhealthy = light.warn;
        let health_tip = light.tip.clone();
        let mut menu = self
            .menu
            .map(|open| (open, self.menu_view(open, cx).into_any_element()));
        let mut menu_for = |which: Menu| {
            menu.take_if(|(open, _)| *open == which)
                .map(|(_, element)| element)
        };
        let pressed = theme.foreground.opacity(0.1);
        // (the package's own CSS on the header's buttons, Aero's glossy pills: each as GTK's tree has it, its
        // classes and states, worn by a box that paints it; the button inside paints nothing)
        const HEADER: Node = Node::new("headerbar", &[]);
        const HANDLE: Node = Node::new("windowhandle", &[]);
        const START: Node = Node::new("box", &["start"]);
        const END: Node = Node::new("box", &["end"]);
        const CONTROLS: Node = Node::new("box", &[]);
        const TOGGLE: &[&str] = &["toggle", "image-button"];
        const CHECKED: &[&str] = &["checked"];
        let checked = |on: bool| -> &'static [&'static str] { if on { CHECKED } else { &[] } };
        let image_toggle = |classes: &'static [&'static str], on: bool| {
            Node::new("button", classes).with_states(checked(on))
        };
        let looks = |path: &[Node<'_>]| skin.look(path);
        let sidebar_look = looks(&[FRAME, HEADER, HANDLE, START, image_toggle(TOGGLE, self.sidebar)]);
        let health_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            START,
            Node::new("menubutton", &["flat"]),
            image_toggle(TOGGLE, self.menu == Some(Menu::Health)),
        ]);
        let fast_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            END,
            CONTROLS,
            image_toggle(&["toggle", "image-button", "baude-fast"], fast),
        ]);
        let choice = |kind: &'static str, classes: &'static [&'static str], open: bool| {
            looks(&[
                FRAME,
                HEADER,
                HANDLE,
                END,
                CONTROLS,
                Node::new(kind, classes),
                Node::new("button", &["toggle"]).with_states(checked(open)),
            ])
        };
        let model_look = choice("menubutton", &["choice", "model-picker"], self.menu == Some(Menu::Model));
        let effort_look = choice("dropdown", &["choice"], self.menu == Some(Menu::Effort));
        let mode_look = choice("dropdown", &["choice"], self.menu == Some(Menu::Mode));
        let panel_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            END,
            image_toggle(TOGGLE, self.view.side_panel_open),
        ]);
        let menu_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            END,
            Node::new("menubutton", &[]),
            image_toggle(TOGGLE, self.menu == Some(Menu::Main)),
        ]);
        let button_ink = sidebar_look.rest.color.map(hsla).unwrap_or(ink);
        // (GTK's button: 24px tall inside 5px padding; an icon's square, a label's padded 10px)
        let clear = gpui_component::button::ButtonCustomVariant::new(cx)
            .color(gpui::transparent_black())
            .hover(gpui::transparent_black())
            .active(gpui::transparent_black())
            .border(gpui::transparent_black())
            .foreground(button_ink);
        let icon_button = |id: &'static str| {
            Button::new(id)
                .custom(clear.clone())
                .size(px(34.))
        };
        let label_button = |id: &'static str| {
            Button::new(id)
                .custom(clear.clone())
                .h(px(34.))
                .px(px(10.))
        };
        // (where the package paints none, GTK's flat header button: a shade while it's on)
        let plain = |look: &super::skin::CssLook, on: bool| !look.rest.has_background() && on;
        let wear = |id: &'static str, look: &super::skin::CssLook, on: bool, button: Button| {
            skin.wear(id, look, button)
                .rounded(theme.radius)
                .when(plain(look, on), |el| el.bg(pressed))
                .when(look.rest.radius.is_some(), |el| {
                    let [tl, tr, br, bl] = look.rest.radius.unwrap_or_default();
                    el.rounded_tl(px(tl)).rounded_tr(px(tr)).rounded_br(px(br)).rounded_bl(px(bl))
                })
        };
        let ink_of = |look: &super::skin::CssLook| look.rest.color.map(hsla).unwrap_or(button_ink);
        let dropdown = |id: &'static str, look: &super::skin::CssLook, label: String, enabled: bool| {
            let ink = if enabled {
                ink_of(look)
            } else {
                ink_of(look).opacity(0.45)
            };
            label_button(id).child(
                row()
                    .gap(px(6.))
                    .text_color(ink)
                    .child(label)
                    .child(tinted("adwaita/pan-down-symbolic.svg", ink)),
            )
        };
        let title_font = skin.font("title");
        let left = row()
            .gap(px(6.))
            .pl(px(8.))
            .child(wear(
                "sidebar-toggle",
                &sidebar_look,
                self.sidebar,
                icon_button("sidebar-toggle-button")
                    .tooltip(say("window.sidebar_tip", &[]))
                    .child(gpui_component::Icon::new(IconName::PanelLeft).text_color(ink_of(&sidebar_look)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar = !this.sidebar;
                        cx.notify();
                    })),
            ))
            .child(hang(
                wear(
                    "health-light",
                    &health_look,
                    false,
                    icon_button("health-light-button")
                        .tooltip(health_tip)
                        .child(tinted(
                            if unhealthy {
                                "adwaita/dialog-warning-symbolic.svg"
                            } else {
                                "adwaita/document-open-recent-symbolic.svg"
                            },
                            if unhealthy { theme.warning } else { ink_of(&health_look) },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Health, cx))),
                ),
                menu_for(Menu::Health),
                false,
            ));
        let right = row()
            .gap(px(4.))
            .pr(px(4.))
            .when(selected.is_some_and(|m| m.fast) || fast, |el| {
                el.child(wear(
                    "fast",
                    &fast_look,
                    false,
                    icon_button("fast-button")
                        .tooltip(say("chat_header.fast_tip", &[]))
                        .child(tinted(
                            "baude/baude-fast-symbolic.svg",
                            if fast { theme.warning } else { ink_of(&fast_look) },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.setting(ChatSetting::Fast(!fast), cx)
                        })),
                ))
            })
            .when(self.frame.providers.visible(), |el| {
                let choices = &self.frame.providers;
                el.child(hang(
                    wear(
                        "provider",
                        &model_look,
                        false,
                        dropdown("provider-button", &model_look, choices.label(None), !choices.only())
                            .tooltip(choices.tip())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.frame.providers.only() {
                                    this.toggle_menu(Menu::Provider, cx)
                                }
                            })),
                    ),
                    menu_for(Menu::Provider),
                    true,
                ))
            })
            .child(hang(
                wear(
                    "model",
                    &model_look,
                    false,
                    label_button("model-button")
                        .tooltip(say("common.model", &[]))
                        .child(
                            row()
                                .gap(px(6.))
                                .text_color(ink_of(&model_look))
                                .when(!model_name.is_empty(), |el| {
                                    el.child(tinted("baude/baude-claude-symbolic.svg", ink_of(&model_look)))
                                })
                                .child(model_name)
                                .child(tinted("adwaita/pan-down-symbolic.svg", ink_of(&model_look))),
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
                ),
                menu_for(Menu::Model),
                true,
            ))
            .child(hang(
                wear(
                    "effort",
                    &effort_look,
                    false,
                    dropdown(
                        "effort-button",
                        &effort_look,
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
                ),
                menu_for(Menu::Effort),
                true,
            ))
            .child(hang(
                wear(
                    "mode",
                    &mode_look,
                    false,
                    dropdown("mode-button", &mode_look, mode_label, true)
                        .tooltip(say("chat_header.mode_tip", &[]))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Mode, cx))),
                ),
                menu_for(Menu::Mode),
                true,
            ))
            .child(wear(
                "panel-toggle",
                &panel_look,
                self.view.side_panel_open,
                icon_button("panel-toggle-button")
                    .tooltip(say("side_panel.toggle_tip", &[]))
                    .child(gpui_component::Icon::new(IconName::PanelRight).text_color(ink_of(&panel_look)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view.side_panel_open = !this.view.side_panel_open;
                        cx.notify();
                    })),
            ))
            .child(hang(
                wear(
                    "main-menu",
                    &menu_look,
                    false,
                    icon_button("main-menu-button")
                        .tooltip(say("window.menu_tip", &[]))
                        .child(gpui_component::Icon::new(IconName::Menu).text_color(ink_of(&menu_look)))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Main, cx))),
                ),
                menu_for(Menu::Main),
                true,
            ));
        // (the package's own CSS on the bar, IceWM's title gradient: under it, the bar's clear)
        let bar = skin.dress(div().w_full().h(px(metrics.bar)), &header_css);
        bar.child(TitleBar::new()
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
            ))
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
                            )
                            // (right-click: its host menu, sessionsidebar.host_menu)
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(|this, _, _, cx| {
                                    this.menu = Some(Menu::HostMenu);
                                    cx.notify();
                                }),
                            ),
                        {
                            let (a, b, c) = (menu_for(Menu::Host), menu_for(Menu::HostMenu), menu_for(Menu::AddHost));
                            a.or(b).or(c)
                        },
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
        // (the package's own CSS for it first, Aero's white glass; else the skin's glass)
        let top_css = skin.css(&[FRAME, SIDEBAR, Node::new("box", &["sidebar-top"])]);
        let head = if !top_css.is_empty() {
            skin.dress(div().mx(px(6.)).mt(px(6.)), &top_css)
                .child(head)
        } else if dressed {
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
        let words = desktop::query_words(&self.view.sidebar_query);
        let found = self.token_color("found.match", theme.mode.is_dark());
        for group in &self.frame.groups {
            let folded = self.view.folded_groups.contains(&group.key) && !group.bots;
            let key = group.key.clone();
            let start_in = group.start_in.clone();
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
                // (folded: its arrow says so, as markdownview.group_header's)
                .when(folded, |el| el.child(tinted("adwaita/pan-end-symbolic.svg", color)))
                .child(div().flex_1())
                .when_some(start_in, |el, (host, folder)| {
                    // (its +: a blank chat in the folder, on its host, at once: P403)
                    let tip = say("sidebar.new_session_in", &[("folder", group.tooltip.clone().into())]);
                    el.child(
                        div()
                            .id(SharedString::from(format!("group-plus:{}", group.key)))
                            .rounded(px(4.))
                            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                            .tooltip(move |window, cx| {
                                gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                            })
                            .child(
                                gpui_component::Icon::new(IconName::Plus)
                                    .size_4()
                                    .text_color(folder_ink.unwrap_or(theme.foreground)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.start_on(host.clone(), folder.clone(), cx);
                            })),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.view.folded_groups.remove(&key) {
                        this.view.folded_groups.insert(key.clone());
                    }
                    cx.notify();
                }));
            // (sorted by folder, Bots come first with no heading: P310)
            if !group.bots {
                rows = rows.child(heading);
            }
            if folded {
                continue;
            }
            for (at, chat_row) in group.rows.iter().enumerate() {
                let kids = group.rows[at + 1..]
                    .iter()
                    .take_while(|kid| kid.depth > chat_row.depth)
                    .count();
                let chat = &chat_row.item();
                let active = self.view.selected_chat.as_ref() == Some(chat);
                let title = desktop::chat_title(&chat_row.chat);
                // (working, waiting for your answer, done: B-2)
                let dot = match chat_row.dot {
                    Dot::Working => Some(dim),
                    Dot::Waiting => Some(theme.warning),
                    Dot::Done => Some(theme.link),
                    Dot::Inactive => None,
                };
                let bot = chat_row.is_bot;
                let indent = px(14. * chat_row.depth as f32);
                let item = chat.clone();
                // (a Bot: its picture, its initials till it has one, in its avatar colour: P733)
                let picture = bot.then(|| {
                    let size = 32.;
                    let got = desktop::bot_picture_key(&chat_row.chat)
                        .and_then(|key| self.bot_pictures.get(&key).cloned().flatten());
                    match got {
                        Some(png) => img(png).size(px(size)).rounded_full().into_any_element(),
                        None => {
                            // (Adw.Avatar's: its colour's gradient, its initials' ink)
                            let n = desktop::avatar_colour(&title);
                            let dark = theme.mode.is_dark();
                            let token = |part: &str| self.token_color(&format!("avatar.{n}.{part}"), dark);
                            let bottom = token("bottom").unwrap_or(theme.accent);
                            let top = token("top").unwrap_or(bottom);
                            div()
                                .size(px(size))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(gpui::linear_gradient(
                                    180.,
                                    gpui::linear_color_stop(top, 0.),
                                    gpui::linear_color_stop(bottom, 1.),
                                ))
                                .text_color(token("initials").unwrap_or(gpui::white()))
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(size * 0.4))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(desktop::initials(&title))
                                .into_any_element()
                        }
                    }
                });
                let content = row()
                    .id(SharedString::from(format!("{}:{}", chat.host, chat.id)))
                    .gap(px(8.))
                    .pl(indent)
                    .children(picture)
                    // (a title too long for the row fades out where it's cut; what's searched for shaded: B-42, P780)
                    .child(div().flex_1().min_w_0().when(bot, |el| el.font_weight(FontWeight::BOLD)).child(
                        super::fade::fade_text(title.to_string(), desktop::find_spans(&title, &words), found),
                    ))
                    // (its host can't be reached: the crossed-out cloud, "No connection": P384)
                    .when(chat_row.dead, |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("dead:{}", chat.id)))
                                .tooltip(|window, cx| {
                                    gpui_component::tooltip::Tooltip::new(say("sidebar.no_connection", &[]))
                                        .build(window, cx)
                                })
                                .child(tinted("baude/baude-no-connection-symbolic.svg", dim)),
                        )
                    })
                    .children(dot.map(|color| div().size(px(8.)).rounded_full().bg(color)))
                    // (the open chat archived, and its archived agents: where they were, greyed: P698)
                    .when(chat_row.archived_open, |el| el.opacity(0.55))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_chat(item.clone(), window, cx)
                    }));
                rows = rows.child(if dressed {
                    // (its family's look, searched or not: P802, P913)
                    let kind = look.card_for(&chat.id, kids, bot);
                    skin.card(&kind, &chat.id, active, div().child(content))
                        .mx(px(12.))
                } else {
                    // (the package's own CSS on the row, GTK's list.navigation-sidebar > row.chat-row, where it
                    // paints one: IceWM's navy selection; else the tokens' shade)
                    const SELECTED: &[&str] = &["selected"];
                    let css = skin.look(&[
                        FRAME,
                        SIDEBAR,
                        Node::new("list", &["navigation-sidebar"]),
                        Node::new("row", &["chat-row"]).with_states(if active { SELECTED } else { &[] }),
                    ]);
                    let painted = css.rest.has_background();
                    let row = div()
                        .mx(px(10.))
                        .px(px(4.))
                        // (a Bot's twice a chat's height)
                        .h(px(if bot { 48. } else { 29. }))
                        .flex()
                        .items_center()
                        .rounded(px(6.));
                    if painted {
                        let hover = css.hover.clone();
                        skin.dress(row, &css.rest)
                            .hover(move |s| super::skin::refine(s, &hover))
                            .child(content.w_full().px(px(1.)))
                    } else {
                        row.when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                            .when_some(css.rest.color, |el, color| el.text_color(hsla(color)))
                            .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                            .child(content.w_full().px(px(1.)))
                    }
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
            .max_h(px(if menu == Menu::Main { 1200. } else { 420. }))
            .overflow_y_scroll();
        match menu {
            Menu::Health => {
                let list = client_core::health::list(&self.frame.health, &self.frame.health_host, &self.notices);
                let heading = |text: String| div().px(px(8.)).pt(px(6.)).font_weight(FontWeight::BOLD).child(text);
                if let Some(title) = list.title.clone() {
                    entries = entries.child(heading(title));
                    for item in &list.items {
                        entries = entries.child(
                            row()
                                .gap(px(10.))
                                .p(px(8.))
                                .child(icon_of(if item.icon == "drive-harddisk-symbolic" {
                                    "adwaita/drive-harddisk-symbolic.svg"
                                } else {
                                    "adwaita/dialog-warning-symbolic.svg"
                                }))
                                .child(column().child(item.title.clone()).children(item.subtitle.clone().map(|s| {
                                    div().text_sm().text_color(theme.muted_foreground).child(s)
                                }))),
                        );
                    }
                }
                if let Some(memory) = list.memory.clone() {
                    entries = entries.child(div().px(px(8.)).text_sm().text_color(theme.muted_foreground).child(memory));
                }
                entries = entries.child(heading(list.recent_title.clone()));
                if list.recent.is_empty() {
                    entries = entries.child(div().p(px(8.)).text_color(theme.muted_foreground).child(list.nothing.clone()));
                }
                for (notice, when) in &list.recent {
                    entries = entries.child(
                        column()
                            .p(px(8.))
                            .child(notice.words.clone())
                            .child(div().text_sm().text_color(theme.muted_foreground).child(when.clone())),
                    );
                }
            }
            Menu::Provider => {
                let choices = self.frame.providers.clone();
                for (n, (host, keys)) in choices.hosts.iter().enumerate() {
                    if n > 0 {
                        entries = entries.child(div().h(px(1.)).my(px(4.)).bg(theme.border));
                    }
                    entries = entries.child(
                        div().px(px(8.)).pt(px(4.)).text_sm().font_weight(FontWeight::BOLD).text_color(theme.muted_foreground).child(host.clone()),
                    );
                    for (key, name) in keys {
                        let target = choices.pick(key).map(str::to_owned);
                        entries = entries.child(
                            menu_button(SharedString::from(format!("provider-{key}")), name.clone(), choices.picked.as_deref() == Some(key.as_str()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.menu = None;
                                    if let Some(target) = target.clone() {
                                        this.setting(ChatSetting::Model(target), cx);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                }
            }
            Menu::HostMenu => {
                let picked = self.host_for_new();
                let sections = self.network.read(|app| app.hosts.host_menu(picked.as_deref()));
                for (n, section) in sections.into_iter().enumerate() {
                    if n > 0 {
                        entries = entries.child(div().h(px(1.)).my(px(4.)).bg(theme.border));
                    }
                    for (k, (action, label)) in section.into_iter().enumerate() {
                        entries = entries.child(menu_button(("host-menu", n * 10 + k), label, false).on_click(cx.listener(
                            move |this, _, window, cx| {
                                match &action {
                                    HostAction::Deactivate(key, off) => {
                                        this.network.deactivate(key, *off);
                                        let name = this.frame.hosts.iter().find(|h| &h.key == key).map_or(key.clone(), |h| h.label.clone());
                                        this.toast(deactivated_note(&name, *off), cx);
                                        this.menu = None;
                                    }
                                    HostAction::AddHost => {
                                        this.menu = Some(Menu::AddHost);
                                        this.add_host.update(cx, |input, cx| {
                                            input.set_value("", window, cx);
                                            input.focus(window, cx);
                                        });
                                    }
                                }
                                this.refresh(cx);
                            },
                        )));
                    }
                }
            }
            Menu::AddHost => {
                let text = self.add_host.read(cx).value().to_string();
                let ok = AddHost::destination(&text).is_some();
                entries = entries
                    .child(div().p(px(8.)).font_weight(FontWeight::BOLD).child(AddHost::heading()))
                    .child(div().px(px(8.)).child(Input::new(&self.add_host).small()))
                    .child(
                        row()
                            .justify_end()
                            .gap(px(8.))
                            .p(px(8.))
                            .child(flat("add-host-cancel").label(say("common.cancel", &[])).on_click(cx.listener(|this, _, _, cx| {
                                this.menu = None;
                                cx.notify();
                            })))
                            .child(Button::new("add-host-go").primary().small().label(AddHost::verb()).disabled(!ok).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let text = this.add_host.read(cx).value().to_string();
                                    if let Some(place) = AddHost::destination(&text) {
                                        this.network.add(place, true);
                                        this.toast(AddHost::looking(&text), cx);
                                    }
                                    this.menu = None;
                                    cx.notify();
                                },
                            ))),
                    );
            }
            Menu::Main => {
                for entry in self.main_entries.borrow_mut().take().unwrap_or_default() {
                    entries = entries.child(entry);
                }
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
                if menu == Menu::Groups {
                    // (its foot: Group by (Folder, Created, Updated), kept in settings.json, and New Group…: P870)
                    entries = entries
                        .child(div().h(px(1.)).my(px(4.)).bg(theme.border))
                        .child(
                            div()
                                .px(px(8.))
                                .pt(px(4.))
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.muted_foreground)
                                .child(say("sidebar.group_by", &[])),
                        );
                    let now = desktop::group_by(&self.area.settings);
                    for (by, label) in [
                        (SidebarGroupBy::Folder, "common.folder"),
                        (SidebarGroupBy::Created, "sidebar.created"),
                        (SidebarGroupBy::Updated, "sidebar.updated"),
                    ] {
                        entries = entries.child(
                            menu_button(SharedString::from(format!("group-by-{label}")), say(label, &[]), by == now)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.save_setting("sidebar_group", desktop::group_by_value(by));
                                    this.refresh(cx);
                                })),
                        );
                    }
                    entries = entries.child(
                        menu_button("new-group", say("sidebar.new_group_ellipsis", &[]), false).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.menu = None;
                                this.ask_new_group(window, cx);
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
            Menu::Health => 380.,
            Menu::Provider => 240.,
            Menu::HostMenu => 194.,
            Menu::AddHost => 300.,
            Menu::Main => Shell::main_menu_width(),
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
            // (not the bold of the filters' row it hangs from)
            .font_weight(FontWeight::NORMAL)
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
        let entity = cx.entity().downgrade();
        let disclosed = self.disclosed.clone();
        let dark = theme.mode.is_dark();
        let item_skin = Rc::clone(skin);
        let transcript = list(self.list.clone(), move |index, window, cx| {
            transcript_item(
                &item_skin,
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
        let composer = row()
            .items_end()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(6.))
            .py(px(3.))
            .rounded(px(metrics.composer))
            .border_1()
            .map(|el| {
                let css = skin.css(&[FRAME, INSIDE, Node::new("box", &["composer-box"])]);
                if !home && !css.is_empty() {
                    return skin.dress(el, &css);
                }
                match glass.filter(|_| home) {
                    Some(glass) => el.border_color(hsla(glass.edge)).bg(hsla(glass.fill)),
                    None => el.border_color(theme.input).bg(theme.list),
                }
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
                    // (read-only by choice, or archived: no text box at all, ☰ → Read-only session)
                    .when(!self.read_only().0, |c| c.child(composer))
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
            )
            .map(|el| {
                skin.dress(
                    el,
                    &skin.css(&[
                        FRAME,
                        Node::new("box", &["side-panel"]),
                        Node::new("box", &["card"]),
                    ]),
                )
            });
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

#[allow(clippy::too_many_arguments)]
fn transcript_item(
    skin: &Skin,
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
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    code.to_string(),
                                ))
                            }),
                    )
            })
    };
    let item = match item {
        ChatBlock::User(text) => row().justify_end().child(
            skin.dress(
                div()
                    .max_w(relative(0.86))
                    .rounded(px(metrics.bubble))
                    .bg(theme.primary.opacity(0.15))
                    .px(px(12.))
                    .py(px(8.)),
                &skin.css(&[FRAME, INSIDE, Node::new("box", &["user-bubble"])]),
            )
            .child(markdown("user", text, window, cx)),
        ),
        ChatBlock::Reply(text) => column().child(markdown("reply", text, window, cx)),
        ChatBlock::Thinking(text) => column()
            .opacity(0.62)
            .child(markdown("thinking", text, window, cx)),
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
                .map(|el| {
                    skin.dress(
                        el,
                        &skin.css(&[FRAME, INSIDE, Node::new("box", &["tool-card"])]),
                    )
                })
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
fn fxhash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}
