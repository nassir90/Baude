//! The Artifacts page (schema/ui/Artifacts.panel.json): every artifact published or linked in the open chat, newest
//! first, rows as wide and tall as Subagents': its icon (the one its publisher named, else a
//! globe), its title over its version once there's more than one, Open (its link the tooltip) and Copy link ("Link
//! copied"); a click anywhere on it opens it; its description on hover.

use std::{rc::Rc, time::Instant};

use client_core::{copy::say, side_panel::Page};
use gpui::{
    AnyElement, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use frontend_gpui::link_menu::LinkMenu as _;
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
};

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, column, icon},
    },
    icon_path, lists, widgets,
};

/// What the page keeps: when a link was last copied (its "Link copied" shown a moment).
#[derive(Default)]
pub struct State {
    copied: Option<Instant>,
}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let artifacts =
        lists::with(shell, cx, |chat, _, _| chat.work.artifacts.list.clone()).unwrap_or_default();
    let mut card = widgets::boxed_list(skin, metrics, &theme).overflow_hidden();
    if artifacts.is_empty() {
        card = card.child(lists::empty(say("side_panel.no_artifacts", &[]), &theme));
    }
    for (i, artifact) in artifacts.iter().enumerate() {
        let path: SharedString = match artifact.icon_name() {
            Some("baude-map-symbolic") => "baude/baude-map-symbolic.svg".into(),
            Some(name) => format!("adwaita/{name}.svg").into(),
            None => icon_path(Page::Artifacts),
        };
        let (url, url2, url3) = (
            artifact.url.clone(),
            artifact.url.clone(),
            artifact.url.clone(),
        );
        let tip = artifact.tooltip();
        // (an Adwaita button: the text's colour at a tenth behind its bold word)
        let link = artifact.url.clone();
        let open = div()
            .id(SharedString::from(format!("open:{i}")))
            .px(px(14.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(theme.foreground.opacity(0.1))
            .hover(|el| el.bg(theme.foreground.opacity(0.15)))
            .font_weight(gpui::FontWeight::BOLD)
            .cursor_pointer()
            .child(say("common.open", &[]))
            .tooltip(move |window, cx| Tooltip::new(link.clone()).build(window, cx))
            .link_menu(url.as_str())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url)
            });
        let copy = Button::new(SharedString::from(format!("copy:{i}")))
            .ghost()
            .small()
            .tooltip(say("artifacts.copy_link", &[]))
            .child(icon("adwaita/edit-copy-symbolic.svg").text_color(theme.foreground))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(url2.clone()));
                this.side.artifacts.copied = Some(Instant::now());
                cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
                cx.notify();
            }));
        let row = lists::list_row(
            artifact.title().into_any_element(),
            None,
            &artifact.line(),
            vec![icon(path).text_color(theme.primary).into_any_element()],
            vec![open.into_any_element(), copy.into_any_element()],
            false,
            i == 0,
            metrics,
            &theme,
        )
        .id(SharedString::from(format!("artifact:{i}")))
        .cursor_pointer()
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .link_menu(url3.as_str())
        .on_click(move |_, _, cx| cx.open_url(&url3));
        card = card.child(row);
    }
    // (Copy link's "Link copied", toasted over the page a moment)
    let copied = shell
        .side
        .artifacts
        .copied
        .is_some_and(|at| at.elapsed().as_secs_f32() < 2.);
    let _ = window;
    widgets::inset(column().relative().size_full(), cx)
        .child(card)
        .children(copied.then(|| {
            div()
                .absolute()
                .bottom(px(16.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(18.))
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .text_color(theme.popover_foreground)
                        .child(say("tabs.link_copied", &[])),
                )
        }))
        .into_any_element()
}
