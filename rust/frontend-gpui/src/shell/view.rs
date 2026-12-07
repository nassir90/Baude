//! The window drawn: the header bar, the sessions sidebar, the chat (transcript, composer, status line) and the side
//! panel, in the Python app's layout (baudewindow.py, sessionsidebar.py, chatview.py, composerview.py, sidepanel.py)
//! and sizes (schema/tokens), dressed by the theme's skin where it has one.

use std::rc::Rc;

use client_core::{
    copy::say,
    desktop::{self, Dot},
};
use gpui::{
    AnyElement, ClickEvent, Context, Corner, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, anchored, deferred, div, img, list, prelude::FluentBuilder, px, relative,
    svg,
};
use gpui_component::{
    ActiveTheme, IconName, Selectable, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    input::Input,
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
pub(super) struct Metrics {
    pub(super) body: f32,
    pub(super) caption: f32,
    pub(super) bar: f32,
    pub(super) chat_max: f32,
    pub(super) chat_tighten: f32,
    pub(super) chat_h: f32,
    pub(super) message: f32,
    pub(super) card: f32,
    pub(super) composer: f32,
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
pub(super) fn flat(id: impl Into<gpui::ElementId>) -> Button {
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
        let skin = self.skin.clone();
        skin.set_dark(theme.mode.is_dark());
        let metrics = Metrics::of(&self.package);
        let scened = skin.scened();
        // (a theme's ui font; its label font is only for the presents' tags)
        let ui_font = skin.font("ui").unwrap_or(theme.font_family.clone());
        let header = self.header(&skin, metrics, cx);
        let sidebar = self.sidebar.then(|| self.sidebar_view(&skin, metrics, cx));
        self.show_scene(metrics, window);
        // (the boxes the chat's asks' cards need, made here: they need the window)
        self.prepare_asks(window, cx);
        // (queued turns live at the tail of the scrolled conversation list, right under the last message: P288)
        let want_rows = self.rows.len() + self.composer.state.queue.turns.len();
        let have_rows = self.list.item_count();
        if have_rows != want_rows {
            let base = self.rows.len().min(have_rows);
            self.list.splice(base..have_rows, want_rows.saturating_sub(base));
            if want_rows > have_rows {
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: want_rows,
                    offset_in_item: px(0.),
                });
            }
        }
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
            .children(self.chrome_overlays(cx))
            .children(overlays)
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
            .track_focus(&self.transcript_focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !this.area.overlays.is_empty() {
                    this.close_overlay(cx);
                } else {
                    this.transcript_key(event, window, cx);
                }
            }))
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

    pub(super) fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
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
        // (the package's own CSS on the header's buttons, Aero's glossy pills: each as GTK's tree has it, its
        // classes and states, worn by a box that paints it; the button inside paints nothing)
        const HEADER: Node = Node::new("headerbar", &[]);
        const HANDLE: Node = Node::new("windowhandle", &[]);
        const START: Node = Node::new("box", &["start"]);
        const END: Node = Node::new("box", &["end"]);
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
        let pickers = self.header_pickers(ink, &mut menu_for, cx);
        let right = row()
            .gap(px(4.))
            .pr(px(4.))
            .child(pickers)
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            let cwd = this.cwd.clone();
                            this.new_chat_draft(None, cwd, window, cx)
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
        let mention_lit: Option<client_core::state::HostItem> =
            self.composer.list.as_ref().and_then(|(c, picked)| {
                let i = (*picked)?;
                let (host, id) = c.rows.get(i)?.chat.as_ref()?;
                Some(client_core::state::HostItem {
                    host: host.clone(),
                    id: id.clone(),
                })
            });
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
                let is_draft = chat.id == desktop::DRAFT_ID;
                let active = self.view.selected_chat.as_ref() == Some(chat)
                    || (self.view.selected_chat.is_none() && is_draft);
                let title = desktop::chat_title(&chat_row.chat);
                let dot = match chat_row.dot {
                    Dot::Working => Some(dim),
                    Dot::Waiting => Some(theme.warning),
                    Dot::Done | Dot::Inactive => None,
                };
                let indent = px(14. * chat_row.depth as f32);
                let item = chat.clone();
                let is_bot = group.bots && chat_row.depth == 0;
                let bot_pic = is_bot.then(|| self.bot_avatar(&chat.host, &chat.id)).flatten();
                let avatar: Option<AnyElement> = is_bot.then(|| {
                    if let Some(pic) = bot_pic {
                        gpui::img(gpui::ImageSource::Render(pic))
                            .size(px(24.))
                            .rounded_full()
                            .flex_shrink_0()
                            .into_any_element()
                    } else {
                        let initial = title.chars().next().unwrap_or('B').to_uppercase().to_string();
                        div()
                            .size(px(24.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.primary.opacity(0.22))
                            .text_color(theme.foreground)
                            .text_size(px(metrics.caption))
                            .font_weight(FontWeight::BOLD)
                            .flex_shrink_0()
                            .child(initial)
                            .into_any_element()
                    }
                });
                let content = row()
                    .id(SharedString::from(format!("{}:{}", chat.host, chat.id)))
                    .gap(px(8.))
                    .pl(indent)
                    .children(avatar)
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .children(dot.map(|color| div().size(px(8.)).rounded_full().bg(color)))
                    .cursor_pointer()
                    .on_mouse_down(gpui::MouseButton::Right, {
                        let item = item.clone();
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            if item.id != desktop::DRAFT_ID {
                                this.open_row_menu(item.clone(), event.position, cx)
                            }
                        })
                    })
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if item.id == desktop::DRAFT_ID {
                            this.focus_box(window, cx);
                        } else if !this.row_clicked(&item, event) {
                            this.open_chat(item.clone(), window, cx)
                        }
                        cx.notify();
                    }));
                let (mut lit, cut) = self.row_lit(chat);
                if mention_lit.as_ref() == Some(chat) {
                    lit = true;
                }
                let content = content.when(cut, |el| el.opacity(0.55));
                rows = rows.child(if dressed {
                    let kind = look.card_for(&chat.id, 0, group.bots);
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
                        .h(px(if is_bot { 40. } else { 29. }))
                        .flex()
                        .items_center()
                        .rounded(px(6.));
                    if painted {
                        let hover = css.hover.clone();
                        skin.dress(row, &css.rest)
                            .when(lit, |el| el.bg(theme.primary.opacity(0.25)))
                            .hover(move |s| super::skin::refine(s, &hover))
                            .child(content.w_full().px(px(1.)))
                    } else {
                        row.when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                            .when(lit, |el| el.bg(theme.primary.opacity(0.25)))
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
            .max_h(px(if menu == Menu::Main { 1200. } else { 420. }))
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
            Menu::Model | Menu::Mode | Menu::Effort | Menu::Provider => {
                entries = self.picker_entries(menu, entries, cx);
            }
        }
        if menu == Menu::Groups {
            entries = super::chat_chrome::groups_extra(self, entries, cx);
        }
        let width = match menu {
            Menu::Health => 320.,
            Menu::Main => Shell::main_menu_width(),
            Menu::Model => 320.,
            Menu::Provider => 240.,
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
        let queued: Rc<Vec<_>> = Rc::new(self.composer.state.queue.turns.clone());
        let accent = theme.ring;
        let mut ctx = self.transcript_ctx(f32::from(window.viewport_size().height) - metrics.bar - 120., cx);
        ctx.chat_max = metrics.chat_max;
        let queue_ctx = ctx.clone();
        let queue_theme = theme.clone();
        let queue_shell = cx.entity().downgrade();
        let transcript = list(self.list.clone(), move |index, _window, _cx| {
            let ctx = super::transcript::Ctx {
                row: index,
                ..ctx.clone()
            };
            if let Some(row) = rows.get(index) {
                let marked = found.is_some_and(|f| row.items().contains(&f));
                return div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .when(marked, |d| d.border_l_2().border_color(accent))
                    .px(px(metrics.chat_h))
                    .py(px(metrics.message / 2.))
                    .text_size(px(ctx.look.body))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(metrics.chat_max))
                            .child(super::transcript::row(&history, row, &ctx)),
                    )
                    .into_any_element();
            }
            if let Some(turn) = queued.get(index - rows.len()) {
                return Self::queue_row(
                    index - rows.len(),
                    turn,
                    &ctx,
                    metrics,
                    &queue_theme,
                    queue_shell.clone(),
                )
                .into_any_element();
            }
            div().into_any_element()
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .pt(px(8.));
        let border = theme.border;
        let glass = skin.look.glass.filter(|_| skin.scened());
        // (as themeskin's scene-home rules: while the chat's empty the inside's left clear, a stage for the tree, and
        // the composer sits on glass; once it has something the inside is glass, the scene behind it)
        let home = glass.is_some() && self.history.items.is_empty();
        let mut inside = column()
            .relative()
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
        let (box_border, box_fill) = match glass.filter(|_| home) {
            Some(glass) => (hsla(glass.edge), hsla(glass.fill)),
            None => (theme.input, theme.list),
        };
        let composer = self.composer_box(metrics, box_border, box_fill, &queue_ctx.look, cx);
        let step = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() / client_core::model_menus::DOTS_MS as u128)
            % 3) as u8;
        let status = self.status_bar(metrics, step, cx);
        let empty = self.history.items.is_empty() && self.composer.state.queue.turns.is_empty();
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
            // (an open summary's heading pinned over the chat while it's read: at the inside's top, the chat's)
            .children(if empty { None } else { self.summary_pin(cx) })
            .child(
                column()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(10.))
                    .pt(px(4.))
                    .when(!gates.composer_hidden && !self.read_only().0, |el| el.child(composer))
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

fn filter_label(label: &str, count: usize) -> String {
    if count == 0 {
        label.to_owned()
    } else {
        format!("{label} ({count})")
    }
}

pub(super) fn menu_button(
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

impl Shell {
    /// What the transcript's parts are drawn with (and a code tab's): its chat's paths, what's open, what a click does,
    /// the look. code_max: a code block's most height.
    pub(super) fn transcript_ctx(&self, code_max: f32, cx: &mut Context<Self>) -> super::transcript::Ctx {
        // (a frame of the chat: its paragraphs' places for a selection across them taken again)
        super::transcript::begin_selection_frame(&self.list);
        self.hold_reading_place();
        let theme = cx.theme().clone();
        let history = Rc::clone(&self.history);
        let entity = cx.entity().downgrade();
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
        super::transcript::Ctx {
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
            // (the chat's zoom on its text, as the Python chat's .zoomable font size: the conversation and queue)
            look: {
                let mut look = super::transcript::Look::of(&self.package, &theme, code_max);
                let zoom = self.chrome.zoom.zoom as f32;
                look.body *= zoom;
                look.mono_size *= zoom;
                look
            },
            claude: chat
                .as_ref()
                .and_then(|c| c.model.clone().flatten())
                .is_none_or(|m| client_core::models::program(&m) == "claude"),
            artifacts: Rc::new(history.artifacts.clone()),
            focus: self.transcript_focus.clone(),
            // (every chat's messages can be reverted, but not one only read here: windowdrafts.can_revert)
            can_revert: chat.is_some(),
            row: 0,
            find_query: (self.chrome.find_open && !self.chrome.find.query.is_empty())
                .then(|| self.chrome.find.query.clone()),
            find_current_row: self.found_part().and_then(|part| {
                self.rows.iter().position(|r| r.items().contains(&part))
            }),
            chat_max: 860.,
        }
    }
}
