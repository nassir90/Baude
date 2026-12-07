//! Meta shell (metashell.MetaShell): Ctrl+/ opens a one-line minibuffer under the main area to ask Meta, as wide as
//! it (schema/ui MetaShell.region). Meta's own box comes down into it: the name in the accent, then the box. Asked,
//! what was asked stays, greyed, with a thin bar running along the top while Meta works; then it closes once Meta
//! changed something, holds a form Meta brought up over the box, or says Meta's answer in a line over it.

use std::{collections::BTreeSet, rc::Rc, time::Duration};

use client_core::{
    copy::say,
    meta::{NAME, forms},
    state::MainPage,
};
use gpui::{
    AnyElement, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px, relative,
};
use gpui_component::ActiveTheme;

use super::{
    Shell,
    skin::Skin,
    view::{Metrics, column, flat, row, tinted},
};

pub(super) struct MetashellState {
    pub(super) open: bool,
    /// Where the keys were before it opened (given back as it closes).
    back_to: Option<FocusHandle>,
    /// The line itself, focused while Meta works (Esc stops it).
    focus: FocusHandle,
    /// What was asked, greyed while Meta works.
    asked: Option<String>,
    /// Meta's answer, in a line over the box.
    echo: Option<String>,
    /// Forms held over the box (their ids), out of their replies till they're done.
    pub(super) held: Vec<String>,
    /// The forms and actions there were as a turn began: what it brought up or did, told apart at its end.
    before: Option<(BTreeSet<String>, BTreeSet<String>)>,
    was_busy: bool,
}

impl MetashellState {
    pub(super) fn new(_window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self {
            open: false,
            back_to: None,
            focus: cx.focus_handle(),
            asked: None,
            echo: None,
            held: Vec::new(),
            before: None,
            was_busy: false,
        }
    }
}

fn ids(specs: &[serde_json::Value]) -> BTreeSet<String> {
    specs.iter().filter_map(|s| s["id"].as_str().map(str::to_owned)).collect()
}

impl Shell {
    /// Ctrl+/: opened, or closed again.
    pub(super) fn meta_shell_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.meta_shell.open && self.view.main != MainPage::Meta {
            self.meta_shell_close(window, cx);
        } else {
            self.meta_shell_open(window, cx);
        }
    }

    /// Meta's box down here, the focus in it; Meta's page already shown: its box focused there.
    pub(super) fn meta_shell_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.main != MainPage::Meta && !self.meta_shell.open {
            self.meta_shell.back_to = window.focused(cx);
            self.meta_shell.open = true;
            self.meta_shell.echo = None;
            let busy = self.meta.busy;
            self.meta_shell_busy(busy, window, cx);
        }
        self.meta.input.update(cx, |i, cx| i.focus(window, cx));
        cx.notify();
    }

    /// Meta's box (and the form held) back in Meta's page, the keys back where they were.
    pub(super) fn meta_shell_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.meta_shell.open {
            return;
        }
        let s = &mut self.meta_shell;
        s.open = false;
        s.held.clear();
        s.asked = None;
        s.echo = None;
        match s.back_to.take() {
            Some(f) => window.focus(&f),
            None => self.composer.update(cx, |i, cx| i.focus(window, cx)),
        }
        cx.notify();
    }

    /// Meta at work, or done: what was asked greyed and the bar running; at its end, what came of it.
    pub(super) fn meta_shell_busy(&mut self, busy: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.meta_shell.open {
            self.meta_shell.was_busy = busy;
            return;
        }
        let Some(core) = self.meta_core() else { return };
        if busy {
            let c = core.borrow();
            let asked = c.store.messages.iter().rev().find(|m| m["role"] == "user").and_then(|m| m["text"].as_str()).unwrap_or("");
            self.meta_shell.asked = Some(asked.split_whitespace().collect::<Vec<_>>().join(" "));
            let actions: BTreeSet<String> = c.store.actions.iter().filter_map(|a| a["id"].as_str().map(str::to_owned)).collect();
            self.meta_shell.before = Some((ids(&forms::all_specs(&c)), actions));
            drop(c);
            self.meta_shell.held.clear();
            self.meta_shell.echo = None;
            window.focus(&self.meta_shell.focus);
        } else {
            self.meta_shell.asked = None;
            if self.meta_shell.was_busy || self.meta_shell.before.is_some() {
                cx.defer_in(window, |this, window, cx| this.meta_shell_turn_ended(window, cx));
            }
        }
        self.meta_shell.was_busy = busy;
        cx.notify();
    }

    /// A turn's end: a form it brought up held over the box; something it changed, the shell closed; else its answer
    /// in a line over the box.
    fn meta_shell_turn_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((forms_before, actions_before)) = self.meta_shell.before.take() else { return };
        if !self.meta_shell.open {
            return;
        }
        let Some(core) = self.meta_core() else { return };
        let c = core.borrow();
        let new: Vec<String> = forms::all_specs(&c)
            .iter()
            .filter(|s| s["state"].as_str().unwrap_or("open") == "open")
            .filter_map(|s| s["id"].as_str().map(str::to_owned))
            .filter(|id| !forms_before.contains(id))
            .collect();
        let acted = c.store.actions.iter().any(|a| a["id"].as_str().is_some_and(|id| !actions_before.contains(id)));
        let reply = c.store.messages.last().filter(|m| m["role"] == "meta").and_then(|m| m["text"].as_str()).unwrap_or("").to_owned();
        drop(c);
        if !new.is_empty() {
            self.meta_shell.held = new;
            self.meta.input.update(cx, |i, cx| i.focus(window, cx));
            // (once they're all submitted or cancelled, the shell's done)
            cx.spawn_in(window, async move |weak, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                    let done = weak.update(cx, |this, _| {
                        let held = this.meta_shell.held.clone();
                        if held.is_empty() {
                            return None;
                        }
                        let core = this.meta_core()?;
                        let c = core.borrow();
                        let specs = forms::all_specs(&c);
                        Some(held.iter().all(|id| {
                            specs.iter().find(|s| s["id"] == id.as_str()).is_none_or(|s| s["state"].as_str().unwrap_or("open") != "open")
                        }))
                    });
                    match done {
                        Ok(Some(true)) => {
                            cx.background_executor().timer(Duration::from_millis(600)).await;
                            let _ = weak.update_in(cx, |this, window, cx| this.meta_shell_close(window, cx));
                            break;
                        }
                        Ok(Some(false)) => {}
                        _ => break,
                    }
                }
            })
            .detach();
        } else if acted {
            self.meta_shell_close(window, cx);
        } else {
            let line = reply.split_whitespace().collect::<Vec<_>>().join(" ");
            self.meta_shell.echo = (!line.is_empty()).then_some(line);
            self.meta.input.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
    }

    /// Drawn under the main area (not under the side panel) while it's open.
    pub(super) fn metashell_view(
        &mut self,
        _skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.meta_shell.open || self.view.main == MainPage::Meta {
            return div().into_any_element();
        }
        let theme = cx.theme().clone();
        let busy = self.meta_shell.asked.is_some();
        // (the bar: a run of the accent sliding along the top while Meta works)
        let bar = busy.then(|| {
            let at = (self.meta.tick % 10) as f32 / 10.;
            div()
                .relative()
                .h(px(3.))
                .w_full()
                .overflow_hidden()
                .child(div().absolute().top_0().bottom_0().left(relative(at * 0.8)).w(relative(0.2)).bg(theme.primary))
        });
        let held = self.meta_shell.held.clone();
        let core = self.meta_core();
        let mut forms_el = column().gap(px(6.)).mx(px(8.)).mt(px(8.));
        let mut any = false;
        if let Some(core) = core {
            let specs: Vec<_> = {
                let c = core.borrow();
                forms::all_specs(&c).into_iter().filter(|s| s["id"].as_str().is_some_and(|id| held.iter().any(|h| h == id))).map(|s| forms::view(&c, &s)).collect()
            };
            for f in specs {
                any = true;
                forms_el = forms_el.child(self.meta_form(&f, metrics, window, cx));
            }
        }
        let echo = self.meta_shell.echo.clone().map(|e| div().mx(px(14.)).mt(px(8.)).py(px(2.)).line_clamp(3).child(e));
        let (exhausted, tip, working) = self
            .meta_core()
            .map(|c| {
                let c = c.borrow();
                (c.exhausted().is_some(), c.send_tip(), c.busy() || self.meta.busy)
            })
            .unwrap_or_default();
        let line = row()
            .gap(px(8.))
            .pl(px(12.))
            .pr(px(6.))
            .py(px(6.))
            .child(div().text_color(theme.primary).font_weight(gpui::FontWeight::BOLD).child(NAME))
            .map(|el| match self.meta_shell.asked.clone() {
                Some(asked) => el
                    .child(div().flex_1().min_w_0().truncate().py(px(5.)).text_color(theme.muted_foreground).opacity(0.55).child(asked))
                    .child(
                        flat("meta-shell-stop")
                            .child(tinted("adwaita/media-playback-stop-symbolic.svg", theme.foreground))
                            .tooltip(say("common.stop", &[]))
                            .on_click(cx.listener(|this, _, w, cx| {
                                if let Some(c) = this.meta_core() {
                                    c.borrow_mut().stop();
                                }
                                this.meta_pump(w, cx);
                            })),
                    ),
                None => el.child(div().flex_1().min_w_0().child(self.meta_box(metrics, false, exhausted, working, tip, cx))),
            });
        column()
            .id("meta-shell")
            .track_focus(&self.meta_shell.focus)
            .flex_shrink_0()
            .mt(px(4.))
            .border_t_1()
            .border_color(theme.border)
            .px(px(10.))
            .pt(px(4.))
            .pb(px(6.))
            // (Esc the box, its @ list and the form didn't take: Meta stopped if it's at work, else the shell closed)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, w, cx| {
                if e.keystroke.key != "escape" || e.keystroke.modifiers.control || e.keystroke.modifiers.alt {
                    return;
                }
                cx.stop_propagation();
                if this.meta_core().is_some_and(|c| c.borrow().busy()) || this.meta_shell.asked.is_some() {
                    if let Some(c) = this.meta_core() {
                        c.borrow_mut().stop();
                    }
                    this.meta_pump(w, cx);
                } else {
                    this.meta_shell_close(w, cx);
                }
            }))
            .children(bar)
            .when(any, |el| el.child(forms_el))
            .children(echo)
            .child(line)
            .into_any_element()
    }
}
