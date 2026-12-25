//! Pieces the side panel's pages share: a boxed list card and its empty line (boxed-list).

use client_core::side_panel::BackTo;
use gpui::{
    AnyElement, App, ClickEvent, Div, IntoElement, ParentElement, SharedString, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_kit::Theme;

use crate::{
    skin::Skin,
    ui::{Metrics, column, flat, icon, row},
};

/// Every page's column of cards, inset alike from the panel's sides (GTK's widgets::inset): 10px in at the start,
/// 10px + gap.inside at the end (clear of the scrollbar), 10px at the top and bottom. One width for every page's cards.
pub fn inset<E: Styled>(el: E, cx: &App) -> E {
    el.pl(px(10.)).pr(px(inset_end(cx))).py(px(10.))
}

/// The column's end inset: past the scrollbar (GTK's widgets::inset_end).
pub fn inset_end(cx: &App) -> f32 {
    10. + crate::theme::number_or("gap.inside", 6., cx)
}

/// A boxed list's card: rounded, outlined, the list colour (frosted over a theme's scene).
pub fn boxed_list(skin: &Skin, metrics: Metrics, theme: &Theme) -> Div {
    // (a package's own CSS for it, as its GTK look has it (.boxed-list: IceWM's bevelled grey box), over the rest: what
    // it doesn't say left as below)
    let css = skin.css(&[baude_theme::stylesheet::Node::new("list", &["boxed-list"])]);
    let pane = skin
        .look
        .glass
        .filter(|_| skin.scened())
        .map(|glass| glass.pane);
    let card_bg = match pane {
        Some(pane) => theme.list.opacity(pane),
        None => theme.list,
    };
    let card = column()
        .rounded(px(metrics.card + 4.))
        .border_1()
        .border_color(theme.border)
        .bg(card_bg)
        .when(
            skin.look.surface("toolCard") == Some("blob") || skin.look.blob.is_some(),
            |el| el.rounded(px(18.)),
        );
    if css.is_empty() { card } else { skin.dress(card, &css) }
}

/// A page's empty-state line, inside its boxed list.
pub fn empty(text: String, theme: &Theme) -> impl IntoElement {
    div()
        .py(px(20.))
        .w_full()
        .text_center()
        .text_color(theme.muted_foreground)
        .child(crate::words::words(SharedString::from(format!("empty-{text}")), text))
}

/// A page's detail header (list to detail): a row's (status, the title over its line, back at the end where the row's
/// › was: the subagent, process and side question details) or a card's (back at the start, then the title: Signal's
/// name), the back button's tooltip saying where it goes (BackTo).
#[allow(dead_code, clippy::too_many_arguments)] // (the lists' and Signal's pages draw it)
pub fn detail_header(
    id: &'static str,
    to: BackTo,
    status: Option<AnyElement>,
    title: String,
    info: Option<String>,
    metrics: Metrics,
    theme: &Theme,
    on_back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    detail_header_with(id, to, status, title, info, None, metrics, theme, on_back)
}

/// detail_header with a button of the page's own just before its back.
#[allow(clippy::too_many_arguments)]
pub fn detail_header_with(
    id: &'static str,
    to: BackTo,
    status: Option<AnyElement>,
    title: String,
    info: Option<String>,
    button: Option<AnyElement>,
    metrics: Metrics,
    theme: &Theme,
    on_back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let back = flat(id)
        .tooltip(to.tip())
        .child(icon("adwaita/go-previous-symbolic.svg").text_color(theme.foreground))
        .on_click(on_back);
    let heading = div()
        .font_weight(gpui::FontWeight::BOLD)
        .truncate()
        .child(title);
    if to.at_start() {
        return row()
            .gap(px(6.))
            .px(px(8.))
            .py(px(6.))
            .child(back)
            .child(heading.flex_1().min_w_0());
    }
    row()
        .gap(px(6.))
        .pl(px(15.))
        .pr(px(12.))
        .py(px(6.))
        .children(status)
        .child(
            column()
                .flex_1()
                .min_w_0()
                .ml(px(6.))
                .gap(px(2.))
                // (cut short in a row of its own: in a column, GPUI measures it at nothing and draws only "…")
                .child(row().w_full().child(heading.flex_1().min_w_0()))
                .when_some(info, |el, info| {
                    el.child(
                        div()
                            .text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground)
                            .child(info),
                    )
                }),
        )
        .child(row().flex_none().gap(px(2.)).children(button).child(back))
}
