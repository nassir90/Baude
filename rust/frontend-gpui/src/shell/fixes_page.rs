//! ☰ → Ongoing Feedback in Baude's window: frontend_gpui::fixes_ui's page (Record's too), shown as the main area's
//! aside, its Merge and Discard asked in Baude's own alert, its pictures opened in the large view.

#[allow(unused_imports)]
use super::lightbox::{LargeView as _, LargeViewHost as _};
use std::sync::Arc;

use frontend_gpui::fixes_ui::{self, FixesHost, FixesPage};
use gpui::{AnyElement, Context, Window};

use super::{
    Shell,
    area::{AlertAction, Choice, Overlay},
    lightbox::Shown,
};

impl Shell {
    /// ☰ → Ongoing Feedback: the page shown, read at once and again while it's shown.
    pub(super) fn open_fixes(&mut self, cx: &mut Context<Self>) {
        // (its tab in front, read at once: select_tab)
        let shown = self.fixes_tab_shown();
        self.open_fixes_tab(cx);
        if shown {
            fixes_ui::open(self, cx);
        }
    }

    /// Merge or Discard confirmed (AlertAction::Fixes).
    pub(super) fn fixes_act(&mut self, what: &'static str, cx: &mut Context<Self>) {
        fixes_ui::act(self, what, cx);
    }

    /// The page.
    pub(super) fn fixes_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        fixes_ui::view(self, window, cx)
    }
}

impl FixesHost for Shell {
    fn fixes(&mut self) -> &mut FixesPage {
        &mut self.fixes
    }

    fn fixes_ref(&self) -> &FixesPage {
        &self.fixes
    }

    fn fixes_client(&self) -> Option<client_core::connection::Client> {
        self.frame.local.as_ref().and_then(|h| self.network.client(h))
    }

    fn fixes_runtime(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    fn fixes_shown(&self) -> bool {
        self.fixes_tab_shown()
    }

    fn fixes_toast(&mut self, said: String, cx: &mut Context<Self>) {
        self.toast(said, cx);
    }

    fn fixes_ask(&mut self, heading: String, body: String, go: String, destructive: bool, what: &'static str, _: &mut Window, cx: &mut Context<Self>) {
        let choice = if destructive {
            Choice::destructive("go", go)
        } else {
            Choice { id: "go", label: go, kind: super::prefs_kit::Response::Suggested }
        };
        self.area.overlays.push(Overlay::Alert {
            id: "fixes-confirm",
            heading,
            body: Some(body),
            choices: vec![Choice::plain("cancel", client_core::copy::say("common.cancel", &[])), choice],
            action: AlertAction::Fixes { what },
        });
        cx.notify();
    }

    fn fixes_open_picture(&mut self, data: Arc<client_core::encoded::Encoded>, name: String, path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let shown = Shown { data, name, path, ..Default::default() };
        self.open_picture_among(&shown, Some(vec![shown.clone()]), None, window, cx);
    }

    fn fixes_send_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_feedback(window, cx);
    }
}
