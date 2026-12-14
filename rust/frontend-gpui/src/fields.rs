//! A search field as every list's and dropdown's is (the model search's: GTK's entry in a popover): its box a tint of
//! the text on the popover, rounded, a button's height, the field inside drawn without a frame of its own. One look for
//! them all (owner, 2026-12-14: search boxes in dropdowns in one colour, the address bar too).

use gpui::{App, Div, IntoElement, ParentElement, Styled, div, px};
use gpui_kit::{ActiveTheme, input::Input};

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
