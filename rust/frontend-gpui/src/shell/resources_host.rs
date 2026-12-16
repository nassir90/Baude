//! Baude's window as the host of ☰'s views (frontend_gpui::resources, Record's too): kept in res_views, its
//! settings.json, its hosts through call_host, its toasts and alerts, the host list's search, windows of their own.

use client_core::{copy::say, state::Settings};
use frontend_gpui::resources::{ResAsk, ResViews, ResourcesHost};
use gpui::{Context, Entity, Window};
use gpui_kit::input::InputState;

use super::{
    Shell,
    area::{AlertAction, Choice, Overlay},
};

impl ResourcesHost for Shell {
    fn views(&self) -> &ResViews {
        &self.res_views
    }

    fn views_mut(&mut self) -> &mut ResViews {
        &mut self.res_views
    }

    fn res_settings(&self) -> &Settings {
        &self.area.settings
    }

    fn res_save_setting(&mut self, change: impl FnOnce(&mut Settings)) {
        self.save_setting(change);
    }

    fn res_network(&self) -> &client_core::network::Network {
        &self.network
    }

    fn res_runtime(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    fn res_local(&self) -> Option<String> {
        self.frame.local.clone()
    }

    fn res_host_for_new(&self) -> Option<String> {
        self.host_for_new()
    }

    fn res_toast(&mut self, said: impl Into<String>, cx: &mut Context<Self>) {
        self.toast(said.into(), cx);
    }

    fn res_ask(&mut self, id: &'static str, heading: String, body: String, go: String, ask: ResAsk, cx: &mut Context<Self>) {
        let (key, action) = match ask {
            ResAsk::DockerRemove { id, context, host } => ("remove", AlertAction::DockerRemove { id, context, host }),
            ResAsk::KubeDelete { name, namespace, context, server, host, force } => {
                ("delete", AlertAction::KubeDelete { name, namespace, context, server, host, force })
            }
        };
        self.area.overlays.push(Overlay::Alert {
            id,
            heading,
            body: Some(body),
            choices: vec![Choice::plain("cancel", say("common.cancel", &[])), Choice::destructive(key, go)],
            action,
        });
        cx.notify();
    }

    fn res_host_search(&self) -> &Entity<InputState> {
        &self.host_search
    }

    fn res_list_opened(&mut self, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.list_opened(placeholder, window, cx);
    }

    fn res_list_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host_list_closed(window, cx);
    }

    fn res_call_host<Q: client_core::wire::Message + Send + Sync + 'static, R: client_core::wire::Message + Send + 'static>(
        &mut self,
        remote: &str,
        request: Q,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<R, String>, &mut Context<Self>) + 'static,
    ) {
        self.call_host(remote, request, cx, then);
    }

    fn res_open_view_window(&mut self, kind: &str, host: String, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.open_view_window(kind, host, window, cx)
    }

    fn res_can_move_out(&self) -> bool {
        true
    }

    fn res_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = gpui::Focusable::focus_handle(self.composer.read(cx), cx);
        window.focus(&composer, cx);
    }

    fn res_close_menu(&mut self) {
        self.menu = None;
    }
}
