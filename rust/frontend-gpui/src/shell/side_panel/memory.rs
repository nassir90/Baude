//! The Memory page (schema/ui/Memory.panel.json): the open chat's Bot's docs (a Bot's own, or a Bot's chat's Bot's:
//! client_core::side_panel::memory::memory_of), in the docs pane (shell/docs_pane.rs) any notebook of docs is shown
//! in.

use std::rc::Rc;

use client_core::{
    docs::DocsTarget,
    side_panel::memory::{full_width, memory_of, working},
};
use gpui::{
    AnyElement, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
};

use super::super::{
    Shell,
    docs_pane::DocsPane,
    skin::{Skin, hsla},
    view::Metrics,
};

/// What the page keeps while another is shown: its pane, whose docs it shows, and whether its agent was at work.
#[derive(Default)]
pub struct State {
    pub(in crate::shell) pane: Option<Entity<DocsPane>>,
    shown: Option<DocsTarget>,
    busy: bool,
}

/// The page's pane, made as it's first shown, or as the app starts where the one before quit with pages unsaved: it
/// saves them.
pub(in crate::shell) fn pane(shell: &mut Shell, cx: &mut Context<Shell>) -> Entity<DocsPane> {
    if let Some(pane) = &shell.side.memory.pane {
        return pane.clone();
    }
    let (network, runtime) = (shell.network.clone(), shell.runtime.clone());
    let pane = cx.new(|cx| DocsPane::new(network, runtime, cx));
    // (a bookmark's chat: link followed: its chat opened here (BaudeInternal#621))
    cx.subscribe(&pane, |shell, _, event: &super::super::docs_pane::DocsEvent, cx| {
        let super::super::docs_pane::DocsEvent::OpenChat(session) = event;
        shell.open_chat_by_id(session.clone(), cx);
    })
    .detach();
    shell.side.memory.pane = Some(pane.clone());
    pane
}

/// What's written in the Memory page saved now (the app quitting).
pub fn stop(state: &State, cx: &mut gpui::App) {
    if let Some(pane) = state.pane.clone() {
        pane.update(cx, |p, cx| p.stop(cx));
    }
}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    _metrics: Metrics,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let pane = pane(shell, cx);
    let item = shell.view.selected_chat.clone();
    let chat = shell.current().cloned();
    let target = match (&item, &chat) {
        (Some(item), Some(chat)) => shell.network.read(|app| memory_of(app, item, chat)),
        _ => None,
    };
    let busy = chat.as_ref().is_some_and(working);
    let full = shell
        .side
        .frame
        .settings
        .as_ref()
        .is_none_or(|s| full_width(&s.current()));
    let glass = skin
        .look
        .glass
        .filter(|_| skin.scened())
        .map(|g| (hsla(g.edge), g.pane));
    let state = &mut shell.side.memory;
    let (changed, turn_ended) = (state.shown != target, state.busy && !busy);
    let first = state.shown.is_none();
    state.busy = busy;
    state.shown = target.clone();
    let scene = shell.side.scene.clone();
    pane.update(cx, |pane, cx| {
        pane.set_full_width(full);
        pane.glass = glass;
        if changed {
            if first {
                pane.set_scene(&scene);
            }
            pane.show(target, cx);
        } else if turn_ended {
            pane.refresh(cx);
        }
    });
    div().size_full().child(pane).into_any_element()
}
