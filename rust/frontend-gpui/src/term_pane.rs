//! Tabs of terminals (GTK's terminal::Pane): Multiplex's window and Baude's ☰ → Terminal are the same tabs. Each a
//! [`Terminal`] (here or on a host); the one picked shown, a strip of them over it while there's more than one, ✕ on
//! the picked one; a terminal's own keys add, close and step through them. Its owner says what a new tab runs
//! ([`PaneEvent::NewTab`]) and what happens once the last is closed ([`PaneEvent::Empty`]).

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Context, Entity, EventEmitter, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, Subscription, div, prelude::FluentBuilder,
    px,
};

use crate::term::{Emitted, Run, Terminal};

/// What a pane tells its owner.
pub enum PaneEvent {
    /// A new tab asked for (Cmd+T in a terminal): its owner adds it, running what it runs.
    NewTab,
    /// Its last tab closed.
    Empty,
    /// A tab added, closed or picked, or a title changed: drawn again.
    Changed,
}

static MADE: AtomicU32 = AtomicU32::new(0);

/// A new terminal's id, by which a Bot's tools reach it: this process's, then its count (every pane's).
pub fn next_id() -> String {
    format!("{}.{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed) + 1)
}

pub struct Pane {
    pub terms: Vec<Entity<Terminal>>,
    pub selected: usize,
    /// The window it's drawn in (focus goes there): moved out, another.
    window: Option<AnyWindowHandle>,
    subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaneEvent> for Pane {}

impl Default for Pane {
    fn default() -> Self {
        Self { terms: Vec::new(), selected: 0, window: None, subscriptions: Vec::new() }
    }
}

impl Pane {
    /// The window it's drawn in now, its picked terminal focused there.
    pub fn set_window(&mut self, window: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        self.window = window;
        self.focus_current(cx);
    }

    pub fn current(&self) -> Option<Entity<Terminal>> {
        self.terms.get(self.selected).cloned()
    }

    /// A tab added running run, picked and focused.
    pub fn add(&mut self, run: Run, title: Option<String>, cx: &mut Context<Self>) -> Entity<Terminal> {
        let term = cx.new(|cx| Terminal::new(next_id(), run, title, cx));
        let sub = cx.subscribe(&term, |this, term, event: &Emitted, cx| match event {
            // (a program a Bot ran stays to be read, "(ended)"; one its user ended goes)
            Emitted::Exited => {
                if term.read(cx).kept_to_read() {
                    cx.emit(PaneEvent::Changed);
                    cx.notify();
                } else {
                    this.close_tab(&term, cx);
                }
            }
            Emitted::Titled => {
                cx.emit(PaneEvent::Changed);
                cx.notify();
            }
            Emitted::NewTab => cx.emit(PaneEvent::NewTab),
            Emitted::CloseTab => this.close_tab(&term, cx),
            Emitted::Step(by) => {
                let n = this.terms.len() as isize;
                if n > 0 {
                    let at = (this.selected as isize + by).rem_euclid(n) as usize;
                    this.pick(at, cx);
                }
            }
            Emitted::Pick(at) => {
                if *at < this.terms.len() {
                    this.pick(*at, cx);
                }
            }
        });
        self.subscriptions.push(sub);
        self.terms.push(term.clone());
        // (Bots' terminal tools reach it: after this update, as a Bot's own open comes here from inside theirs)
        let reached = term.clone();
        cx.defer(move |cx| crate::term_bots::bots(cx).update(cx, |b, cx| b.add(reached, cx)));
        self.hide_current(cx);
        self.selected = self.terms.len() - 1;
        self.focus_current(cx);
        cx.emit(PaneEvent::Changed);
        cx.notify();
        term
    }

    /// A tab closed (its program stopped); the last one's closing said ([`PaneEvent::Empty`]).
    pub fn close_tab(&mut self, term: &Entity<Terminal>, cx: &mut Context<Self>) {
        let Some(at) = self.terms.iter().position(|t| t == term) else { return };
        let term = self.terms.remove(at);
        term.update(cx, |t, _| t.stop());
        let gone = term.clone();
        cx.defer(move |cx| crate::term_bots::bots(cx).update(cx, |b, _| b.remove(&gone)));
        if self.selected >= self.terms.len() {
            self.selected = self.terms.len().saturating_sub(1);
        } else if at < self.selected {
            self.selected -= 1;
        }
        if self.terms.is_empty() {
            cx.emit(PaneEvent::Empty);
        } else {
            self.focus_current(cx);
            cx.emit(PaneEvent::Changed);
        }
        cx.notify();
    }

    /// The tab shown going out of sight (another picked, a new one opened): no longer drawn, its program told it's
    /// lost the focus, if it had it and asked (its draw would have told it, were it drawn).
    fn hide_current(&mut self, cx: &mut Context<Self>) {
        if let Some(term) = self.terms.get(self.selected).cloned() {
            term.update(cx, |t, _| t.hidden());
        }
    }

    /// Every tab's program stopped.
    pub fn stop_all(&mut self, cx: &mut Context<Self>) {
        for term in &self.terms {
            term.update(cx, |t, _| t.stop());
        }
    }

    /// The tab at picked and focused.
    pub fn pick(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.terms.len() {
            if at != self.selected {
                self.hide_current(cx);
            }
            self.selected = at;
            self.focus_current(cx);
            cx.emit(PaneEvent::Changed);
            cx.notify();
        }
    }

    /// The picked terminal focused in its window (outside any update: a terminal's own key can come here).
    pub fn focus_current(&self, cx: &mut Context<Self>) {
        let (Some(window), Some(term)) = (self.window, self.current()) else { return };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let handle = term.read(cx).focus_handle();
                window.focus(&handle, cx);
            });
        });
    }

    /// The terminal a Bot's tools name.
    pub fn find(&self, id: &str, cx: &App) -> Result<Entity<Terminal>, String> {
        self.terms
            .iter()
            .find(|t| t.read(cx).id == id)
            .cloned()
            .ok_or_else(|| format!("no terminal {id} (list_terminals: the ones there are)"))
    }
}

/// How a pane's tab strip is drawn: its ink, and a theme's title font (and its size) if it has one.
#[derive(Clone)]
pub struct StripLook {
    pub ink: Hsla,
    pub font: Option<SharedString>,
    pub size: Pixels,
}

/// The pane's tabs as a strip (libadwaita's tab bar: ✕ on the picked one), while there's more than one; then the
/// picked terminal under it.
pub fn view(pane: &Entity<Pane>, look: StripLook, cx: &App) -> (Option<AnyElement>, Option<Entity<Terminal>>) {
    let p = pane.read(cx);
    let (terms, selected) = (p.terms.clone(), p.selected);
    let current = terms.get(selected).cloned();
    let ink = look.ink;
    let strip = (terms.len() > 1).then(|| {
        let mut strip = div().flex().flex_row().w_full().h(px(34.)).gap(px(2.)).p(px(3.));
        for (i, term) in terms.iter().enumerate() {
            let label = term.read(cx).label();
            let picked = i == selected;
            let (picking, closing_pane, closing) = (pane.clone(), pane.clone(), term.clone());
            strip = strip.child(
                div()
                    .id(("tab", i))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .relative()
                    .rounded(px(6.))
                    .px(px(28.))
                    .text_size(look.size)
                    .when_some(look.font.clone(), |el, font| el.font_family(font))
                    .text_color(ink)
                    .when(picked, |el| el.bg(ink.opacity(0.1)))
                    .hover(|el| el.bg(ink.opacity(0.07)))
                    .child(div().truncate().child(label))
                    .when(picked, |el| {
                        el.child(
                            div()
                                .id(("close", i))
                                .absolute()
                                .right(px(6.))
                                .size(px(20.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|el| el.bg(ink.opacity(0.1)))
                                .child(
                                    gpui_kit::Icon::empty()
                                        .path("adwaita/window-close-symbolic.svg")
                                        .size(px(14.))
                                        .text_color(ink),
                                )
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    closing_pane.update(cx, |this, cx| this.close_tab(&closing, cx));
                                }),
                        )
                    })
                    .on_click(move |_, _, cx| picking.update(cx, |this, cx| this.pick(i, cx))),
            );
        }
        strip.into_any_element()
    });
    (strip, current)
}
