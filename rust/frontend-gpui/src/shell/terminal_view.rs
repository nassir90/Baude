//! ☰ → Terminal over Baude's window (frontend_gpui::term_view, Record's too): a terminal on any host Baude reaches, a
//! new one on the host picked beside New session (or the one ☰'s caret picked).

use std::rc::Rc;

use client_core::connection::{Endpoint, Identity};
use frontend_gpui::{
    term::{Hosted, Run},
    term_view::{Runs, TermView, TermViewEvent},
};
use gpui::{AppContext, Context, Window};

use super::Shell;

impl Shell {
    /// ☰ → Terminal: a terminal on host (None: with terminals there, those shown again; else one on the host picked
    /// beside New session).
    pub(super) fn open_terminal(&mut self, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let view = match self.terminal.clone() {
            Some(view) => view,
            None => {
                // (what a terminal on a host runs on: its address, its name, this machine's as the terminals say it)
                let runs = self.terminal_runs();
                let view = cx.new(|cx| TermView::new(runs, "baude", cx));
                cx.subscribe(&view, |this, _, event: &TermViewEvent, cx| match event {
                    TermViewEvent::Changed => cx.notify(),
                    TermViewEvent::Failed(why) => this.toast(why.clone(), cx),
                })
                .detach();
                self.terminal = Some(view.clone());
                view
            }
        };
        let empty = view.read(cx).pane.read(cx).terms.is_empty();
        let host = host.or_else(|| empty.then(|| self.host_for_new()).flatten());
        let me = window.window_handle();
        view.update(cx, |v, cx| v.open(host, me, cx));
        cx.notify();
    }

    pub(super) fn terminal_runs(&self) -> Runs {
        let (network, runtime) = (self.network.clone(), self.runtime.handle().clone());
        Rc::new(move |key, _| frontend_gpui::term::hosted_run(&network, &runtime, key, None))
    }
}

