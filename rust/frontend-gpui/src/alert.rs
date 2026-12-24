//! A question in a dialog as libadwaita's AdwAlertDialog draws one (the gtk-rs apps' alerts): a 300px card centred in
//! the window, its heading bold and centred, what it says under that, then its two answers side by side, each half
//! the width. Escape cancels; Enter answers yes, but where the answer can't be undone (Destructive), where it cancels,
//! as libadwaita's default response "cancel" (Record's Delete <page>?, Delete <notebook>?: B-55).

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{ActiveTheme, WindowExt, dialog::Dialog};

pub const WIDTH: f32 = 300.;

/// How the yes answer looks: the accent (suggested) or red (destructive).
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Suggested,
    Destructive,
}

/// The alert: heading, what's in it (a line, an entry, a check), the no and yes answers, and what yes does (false
/// keeps the alert open). `tall` is roughly how high what's in it is, to centre the card.
pub struct Alert {
    pub heading: SharedString,
    pub body: Option<AnyElement>,
    pub tall: f32,
    pub cancel: SharedString,
    pub ok: SharedString,
    pub kind: Kind,
}

fn answer(id: &'static str, label: SharedString, bg: gpui::Hsla, fg: gpui::Hsla, hover: gpui::Hsla) -> gpui::Stateful<gpui::Div> {
    div()
        .id(ElementId::from(id))
        .flex_1()
        .h(px(42.))
        .rounded(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .bg(bg)
        .hover(move |el| el.bg(hover))
        .text_color(fg)
        .font_weight(FontWeight::BOLD)
        .child(label)
}

impl Alert {
    pub fn dialog(self, dialog: Dialog, window: &mut Window, cx: &App, yes: Rc<dyn Fn(&mut Window, &mut App) -> bool>) -> Dialog {
        let theme = cx.theme();
        let ink = theme.foreground;
        let (ok_bg, ok_hover) = match self.kind {
            Kind::Suggested => (theme.primary, theme.primary_hover),
            Kind::Destructive => (theme.danger, theme.danger_hover),
        };
        let ok_fg = match self.kind {
            Kind::Suggested => theme.primary_foreground,
            Kind::Destructive => theme.danger_foreground,
        };
        let high = 32. + 26. + 16. + self.tall + 24. + 42. + 24.;
        let top = ((f32::from(window.viewport_size().height) - high) / 2.).max(16.);
        let yes2 = yes.clone();
        let destructive = matches!(self.kind, Kind::Destructive);
        dialog
            .w(px(WIDTH))
            .margin_top(px(top))
            .close_button(false)
            .bg(theme.popover)
            .rounded(px(13.))
            .pt(px(32.))
            .pb(px(24.))
            .on_ok(move |_, window, cx| destructive || yes2(window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .child(crate::words::words("alert-heading", self.heading)),
                    )
                    .when_some(self.body, |el, body| el.child(div().w_full().flex().justify_center().child(body)))
                    .child(
                        div()
                            .mt(px(8.))
                            .w_full()
                            .flex()
                            .gap(px(12.))
                            .child(
                                answer("cancel", self.cancel, ink.opacity(0.1), ink, ink.opacity(0.15))
                                    .cursor_pointer().on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(answer("ok", self.ok, ok_bg, ok_fg, ok_hover).on_click(move |_, window, cx| {
                                if yes(window, cx) {
                                    window.close_dialog(cx);
                                }
                            })),
                    ),
            )
    }
}
