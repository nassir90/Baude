//! The Browser page (schema/ui/Browser.panel.json, browserpane.BrowserPane): the open chat's browser streamed from its
//! host, drawn and driven here. What it is and does is client_core::side_panel::browser::Pane's; BrowserPane draws it
//! (the bar, Emission's tab strip while there are two tabs or more, the prompt cards, the page with the Bot's pointer
//! and glow over it, the line under it), as the side panel's page and in a window of its own when the browser's moved
//! out (BrowserWindow: Emission's bar over the same page).

use std::rc::Rc;

use gpui::{AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, div};

use super::super::{Shell, skin::Skin, view::Metrics};
pub use frontend_gpui::browser_pane::BrowserPane;

/// What the page keeps while another is shown: its pane.
#[derive(Default)]
pub struct State {
    pane: Option<Entity<BrowserPane>>,
}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let (network, handle) = (shell.network.clone(), shell.runtime.handle().clone());
    let pane = shell
        .side
        .browser
        .pane
        .get_or_insert_with(|| {
            cx.new(|cx| BrowserPane::new(network, handle, false, metrics, window, cx))
        })
        .clone();
    let chat = shell.view.selected_chat.clone();
    let dock_width = shell.panel_width_now() - 2. * frontend_gpui::side_pages::PANEL_INSET;
    let scene = shell.side.scene.clone();
    let skin = skin.clone();
    let over = shell.over_browser();
    pane.update(cx, |pane, cx| {
        pane.shell_overlay = over;
        pane.skin = Some(skin);
        pane.metrics = Some(metrics);
        pane.dock_width = dock_width;
        pane.pane.show_chat(chat);
        pane.pane.set_shown(true);
        pane.tick(cx);
        if !pane.scened && pane.pane.whose.is_some() {
            pane.scened = true;
            for ask in &scene {
                pane.pane.scene(ask);
            }
            if scene.iter().any(|s| s == "browser-window") {
                // (over the main window, where it is and as big: the shots' crop sees it)
                pane.window_at = Some(window.bounds());
                pane.disembody(true, window, cx);
            }
        }
        pane.after(cx);
    });
    div().size_full().child(pane).into_any_element()
}

/// The page shown or not (the panel shut, or another page shown): watched only while it is (#304).
pub fn visible(shell: &mut Shell, on: bool, cx: &mut Context<Shell>) {
    if on {
        return;
    }
    if let Some(pane) = &shell.side.browser.pane {
        pane.update(cx, |pane, _| pane.pane.set_shown(false));
    }
}

pub fn remote_profile(shell: &Shell, host: String, cx: &mut App) {
    frontend_gpui::browser_pane::open_profile_window(shell.network.clone(), shell.runtime.handle().clone(),
        Some(shell.skin.clone()), Metrics::of(&shell.package), host, cx);
}
