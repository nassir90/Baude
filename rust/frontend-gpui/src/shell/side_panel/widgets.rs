//! Pieces the side panel's pages share: a boxed list card and its empty line (sidepanel._empty, boxed-list).

use gpui::{Div, Styled, prelude::FluentBuilder, px};
use gpui_component::Theme;

use super::super::{
    skin::Skin,
    view::{Metrics, column},
};

/// A boxed list's card: rounded, outlined, the list colour (frosted over a theme's scene).
pub fn boxed_list(skin: &Skin, metrics: Metrics, theme: &Theme) -> Div {
    let pane = skin
        .look
        .glass
        .filter(|_| skin.scened())
        .map(|glass| glass.pane);
    let card_bg = match pane {
        Some(pane) => theme.list.opacity(pane),
        None => theme.list,
    };
    column()
        .rounded(px(metrics.card + 4.))
        .border_1()
        .border_color(theme.border)
        .bg(card_bg)
        .when(
            skin.look.surface("toolCard") == Some("blob") || skin.look.blob.is_some(),
            |el| el.rounded(px(18.)),
        )
}
