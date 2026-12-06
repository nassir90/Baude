//! The Processes page (schema/ui/Processes.panel.json): the open chat's background commands.

use std::rc::Rc;

use client_core::copy::say;
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div, px};
use gpui_component::ActiveTheme;

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, icon, row},
    },
    widgets,
};

#[derive(Default)]
pub struct State {}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let commands = shell
        .current()
        .and_then(|chat| chat.commands.clone())
        .unwrap_or_default();
    let mut list = widgets::boxed_list(skin, metrics, &theme);
    if commands.is_empty() {
        list = list.child(widgets::empty(say("side_panel.no_processes", &[]), &theme));
    }
    for command in commands {
        list = list.child(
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
    list.into_any_element()
}
