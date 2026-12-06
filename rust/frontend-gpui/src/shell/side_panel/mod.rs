//! The side panel (sidepanel.SidePanel, schema/ui/SidePanel.region.json): a switcher over one page at a time, dressed
//! by the theme's skin (a shelf of presents, orbs). Which pages there are and which show is client_core::side_panel's;
//! each page is drawn by the module named for it here, its state kept in Side.

pub mod artifacts;
pub mod browser;
pub mod files;
pub mod git;
pub mod memory;
pub mod processes;
pub mod side_questions;
pub mod signal;
pub mod subagents;
pub mod tasks;
pub mod widgets;

use std::rc::Rc;

use client_core::side_panel::{self as core, Page};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px, relative,
};
use gpui_component::ActiveTheme;

use super::{
    Shell,
    skin::{Skin, hsla},
    view::{Metrics, column, icon, row},
};

/// The panel's width before it's dragged (the Python app's first width in the scenes' window).
pub const PANEL_WIDTH: f32 = 362.;

/// Each page's state, kept while another page is shown.
#[derive(Default)]
pub struct Side {
    pub page: Page,
    pub memory: memory::State,
    pub browser: browser::State,
    pub tasks: tasks::State,
    pub subagents: subagents::State,
    pub processes: processes::State,
    pub side_questions: side_questions::State,
    pub artifacts: artifacts::State,
    pub files: files::State,
    pub git: git::State,
    pub signal: signal::State,
    /// What the scenes asked of the pages (--scene), for each page to act on once its data's in.
    pub scene: Vec<String>,
}

/// A page's icon as an asset path: its own where schema/icons has it, else its fallback (themed_icon).
pub fn icon_path(page: Page) -> &'static str {
    let (name, fallback) = page.icon();
    let path = |name: &str| format!("adwaita/{name}.svg");
    let pick = if crate::assets::icon(&path(name)).is_some() {
        name
    } else {
        fallback
    };
    Box::leak(path(pick).into_boxed_str())
}

/// The icons of the pages shown for a chat (bot: a Bot's), in order: the shelf's presents are dealt over them.
pub fn shown_icons(bot: bool) -> Vec<&'static str> {
    core::Page::ALL
        .into_iter()
        .filter(|page| bot || !page.bot_only())
        .map(icon_path)
        .collect()
}

impl Shell {
    /// The open chat is a Bot's (its Memory, Browser and Tasks pages shown).
    pub(super) fn bot_chat(&self) -> bool {
        core::is_bot_chat(self.current())
    }

    /// The skin's presents dealt again over the pages shown when the Bot-only pages come or go (themeskin.dress_shelf,
    /// BaudeInternal#592).
    pub(super) fn deal_presents(&mut self) {
        let bot = self.bot_chat();
        if bot != self.skin_bot {
            self.skin_bot = bot;
            if self.skin.look.shelf.is_some() {
                self.skin = Rc::new(Skin::new(&self.package, &shown_icons(bot)));
            }
        }
    }

    /// The panel shown on page.
    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.view.side_panel_open = true;
        self.side.page = page;
        cx.notify();
    }

    /// The page the panel opens on when what opens it names none (the status bar's ⚙ button).
    pub(super) fn show_default_page(&mut self, cx: &mut Context<Self>) {
        let running = subagents::running(self);
        self.show_page(core::default_page(running), cx);
    }

    pub(super) fn side_panel(
        &mut self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let kind = skin.switcher();
        let pages = core::pages(self.current());
        let shown = core::page_for(self.current(), self.side.page);
        self.side.page = shown;
        let mut switcher = row()
            .w_full()
            .justify_between()
            .px(px(6.))
            .pt(px(2.))
            .pb(px(4.));
        for (index, page) in pages.iter().copied().enumerate() {
            let active = shown == page;
            let name = page.title();
            let path = icon_path(page);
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
                    .id(page.key())
                    .flex_none()
                    .flex()
                    .justify_center()
                    .child(face)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.side.page = page;
                        cx.notify();
                    })),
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
        let body = match shown {
            Page::Memory => memory::render(self, skin, metrics, window, cx),
            Page::Browser => browser::render(self, skin, metrics, window, cx),
            Page::Tasks => tasks::render(self, skin, metrics, window, cx),
            Page::Subagents => subagents::render(self, skin, metrics, window, cx),
            Page::Processes => processes::render(self, skin, metrics, window, cx),
            Page::SideQuestions => side_questions::render(self, skin, metrics, window, cx),
            Page::Artifacts => artifacts::render(self, skin, metrics, window, cx),
            Page::Files => files::render(self, skin, metrics, window, cx),
            Page::Git => git::render(self, skin, metrics, window, cx),
            Page::Signal => signal::render(self, skin, metrics, window, cx),
        };
        column()
            .w(px(PANEL_WIDTH))
            .flex_shrink_0()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(8.))
            .child(switcher)
            .child(column().flex_1().min_h_0().child(body))
    }
}
