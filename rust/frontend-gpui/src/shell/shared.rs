//! The Shared docs' page in the main area (shareddocs.py): the Shared row under Meta. The notebook read from the host
//! that keeps it (client_core::shared), its pages beside the page shown, as a Bot's Memory page shows a Bot's docs.
//! Read here: writing and reviewing come with the Memory page's editor (#595), which this page will hold.

use std::rc::Rc;

use client_core::{
    shared::{self, Notebook},
    state::MainPage,
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::ActiveTheme;

use super::{
    Shell,
    skin::Skin,
    view::{Metrics, column, markdown_view, row},
};

pub(super) struct SharedState {
    shown: bool,
    notebook: Option<Notebook>,
    picked: String,
    text: Option<String>,
}

impl SharedState {
    pub(super) fn new(_window: &mut Window, _cx: &mut Context<Shell>) -> Self {
        Self { shown: false, notebook: None, picked: shared::HOME.to_owned(), text: None }
    }
}

impl Shell {
    /// Read from its keeper each time it's opened (this machine's host first).
    pub(super) fn shared_seen(&mut self, cx: &mut Context<Self>) {
        let shown = self.view.main == MainPage::Shared;
        if shown == self.shared.shown {
            return;
        }
        self.shared.shown = shown;
        if !shown {
            return;
        }
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        let mut hosts: Vec<(String, client_core::connection::Client)> = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .filter(|r| r.alive())
                .filter_map(|r| Some((r.key.clone(), r.client.clone()?)))
                .collect()
        });
        hosts.sort_by_key(|(key, _)| Some(key) != here.as_ref());
        let task = self.runtime.spawn(shared::keeper(hosts));
        cx.spawn(async move |weak, cx| {
            let Ok(found) = task.await else { return };
            let _ = weak.update(cx, |this, cx| {
                this.shared.notebook = found;
                this.shared_read(cx);
            });
        })
        .detach();
    }

    fn shared_read(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.shared.notebook.as_ref().map(|n| n.host.clone()) else { return };
        let Some(client) = self.network.client(&host) else { return };
        let page = self.shared.picked.clone();
        let task = self.runtime.spawn(async move { shared::read(&client, &page).await });
        cx.spawn(async move |weak, cx| {
            let Ok(read) = task.await else { return };
            let _ = weak.update(cx, |this, cx| {
                match read {
                    Ok(text) => this.shared.text = Some(text),
                    Err(error) => this.toast(&error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Drawn in the main area while it's shown: its pages, the page picked.
    pub(super) fn shared_view(
        &mut self,
        _skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mut pages = self.shared.notebook.as_ref().map(|n| n.pages.clone()).unwrap_or_default();
        pages.retain(|p| p != shared::HOME);
        pages.insert(0, shared::HOME.to_owned()); // (Home first, written yet or not)
        let picked = self.shared.picked.clone();
        let mut list = column().w(px(220.)).flex_shrink_0().p(px(6.)).gap(px(2.)).border_r_1().border_color(theme.border);
        for page in pages {
            let depth = page.matches(':').count() as f32;
            let on = page == picked;
            let name = page.rsplit(':').next().unwrap_or(&page).to_owned();
            let p = page.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("shared-page-{page}")))
                    .pl(px(10. + 14. * depth))
                    .pr(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .truncate()
                    .cursor_pointer()
                    .when(on, |el| el.bg(theme.foreground.opacity(0.1)).font_weight(FontWeight::MEDIUM))
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shared.picked = p.clone();
                        this.shared_read(cx);
                        cx.notify();
                    })),
            );
        }
        let text = self.shared.text.clone().unwrap_or_default();
        let dark = theme.mode.is_dark();
        let page = div()
            .id("shared-page")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(metrics.chat_max))
                    .p(px(18.))
                    .child(markdown_view(("shared", 0usize), &text, dark, window, cx)),
            );
        row().size_full().items_start().child(list).child(page).into_any_element()
    }
}
