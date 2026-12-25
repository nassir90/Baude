//! A search field as every list's and dropdown's is (the model search's: GTK's entry in a popover): its box a tint of
//! the text on the popover, rounded, a button's height, the field inside drawn without a frame of its own. One look for
//! them all (owner, 2026-12-14: search boxes in dropdowns in one colour, the address bar too).

use gpui::{App, Div, IntoElement, ParentElement, Styled, div, px};
use gpui_kit::{ActiveTheme, input::Input};

/// The address bar: on the theme's own picture where its skin has one (dressed), else in the search look.
pub fn address_field(field: Input, art: Option<&crate::art::Bar>, cx: &App) -> Div {
    let Some(art) = art else { return search_field(field, cx) };
    // (its words in the picture's ink)
    let mut theme = cx.theme().clone();
    if let Some(ink) = art.ink {
        theme.colors.foreground = ink;
        theme.colors.caret = ink;
        theme.colors.muted_foreground = ink.opacity(0.6);
    }
    let words = div().size_full().flex().items_center().text_color(theme.foreground).child(field.appearance(false));
    div().relative().h(px(art.height)).w_full().child(art.picture()).child(crate::worn::worn(theme, words))
}

/// field (an Input, drawn without its own frame) in the search look.
pub fn search_field(field: Input, cx: &App) -> Div {
    div()
        .h(px(34.))
        .w_full()
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(cx.theme().foreground.opacity(0.08))
        .child(field.appearance(false).into_any_element())
}
