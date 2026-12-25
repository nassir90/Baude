//! The media viewer owns only the disclosure and its search field. Capture,
//! destination and all card actions belong to the same voice session as the OS panel.
use client_core::copy::say;
use super::*;
use crate::shell::voice_widget;

pub(in crate::shell) struct ViewerCard {
    epoch: u64,
    pub(super) search: Option<Entity<InputState>>,
}

impl Shell {
    pub(super) fn viewer_card(&self) -> Option<&ViewerCard> {
        self.lightbox.as_ref()?.panel.as_ref()
            .filter(|card| !self.voice.floating && self.voice.widget_active(card.epoch))
    }

    pub(in crate::shell) fn escape_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewer_card().is_none() {
            return self.lightbox_close(window, cx);
        }
        if let Some(viewer) = &mut self.lightbox {
            if viewer.panel.as_mut().and_then(|card| card.search.take()).is_none() {
                viewer.panel = None;
            }
        }
        if let Some(focus) = self.lightbox_focus(window) { window.focus(focus, cx); }
        cx.notify();
    }

    pub(super) fn viewer_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = self.lightbox.as_mut().and_then(|l| l.panel.as_mut()) else { return };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("sidebar.search", &[])));
        cx.subscribe(&search, |_, _, ev, cx| {
            if matches!(ev, InputEvent::Change) { cx.notify(); }
        }).detach();
        search.update(cx, |input, cx| input.focus(window, cx));
        card.search = Some(search);
        cx.notify();
    }

    fn viewer_sessions(&self, search: &Entity<InputState>, bottom: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.entity().downgrade();
        let epoch = self.voice.epoch;
        let pick = Rc::new(move |item, window: &mut Window, cx: &mut App| {
            let _ = owner.update(cx, |s, cx| {
                if !s.viewer_card().is_some_and(|card| card.epoch == epoch && card.search.is_some()) { return; }
                s.escape_viewer(window, cx);
                s.switch_voice(epoch, item, window, cx);
            });
        });
        let size = window.viewport_size();
        view::column().w(px(324.).min(size.width - px(24.)))
            .max_h(px(470.).min(size.height - px(bottom + 12.))).overflow_hidden()
            .bg(cx.theme().popover).text_color(cx.theme().popover_foreground)
            .rounded(px(view::Metrics::of(&self.package).composer)).p(px(6.)).shadow_md()
            .capture_key_down(cx.listener(|shell, key: &gpui::KeyDownEvent, window, cx| {
                if key.keystroke.key == "escape" {
                    shell.escape_spent = true;
                    if !key.is_held { shell.escape_viewer(window, cx); }
                    cx.stop_propagation();
                }
            }))
            .child(voice_widget::sessions(self, search, pick, cx))
            .into_any_element()
    }

    pub(in crate::shell) fn viewer_voice(
        &self, button: impl FnOnce() -> gpui::Stateful<gpui::Div>, bottom: f32, window: &Window, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let epoch = self.voice.epoch;
        let focus = self.lightbox_focus(window)?.clone();
        if self.voice.floating || !self.voice.widget_active(epoch) { return None; }
        let corner = div().absolute().bottom(px(bottom)).right(px(12.));
        if let Some(card) = self.viewer_card() {
            let panel = if let Some(search) = &card.search {
                self.viewer_sessions(search, bottom, window, cx)
            } else {
                let acts = Rc::new(WidgetActs {
                    owner: cx.entity().downgrade(), epoch, floating: false, target: self.voice.widget_target().cloned(),
                });
                voice_widget::card(self.widget_look()?, cx.theme(), Some(acts)).into_any_element()
            };
            return Some(corner.occlude().child(panel)
                .on_mouse_down_out(cx.listener(|s, _, window, cx| {
                    if s.viewer_card().is_some() && s.lightbox_focus(window).is_some() {
                        s.escape_viewer(window, cx);
                    }
                }))
                .into_any_element());
        }
        let tip = say("voice.show_controls", &[]);
        let mic = button().occlude().role(gpui::Role::Button).aria_label(tip.clone())
            .children(gpui_kit::scene::named("voice-mic"))
            .child(prefs_kit::icon("adwaita/audio-input-microphone-symbolic.svg", 16.).text_color(gpui::white()))
            .child(prefs_kit::icon("adwaita/go-up-symbolic.svg", 14.).text_color(gpui::white()))
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |s, _, window, cx| {
                if s.voice.floating || !s.voice.widget_active(epoch) || s.lightbox_focus(window) != Some(&focus) { return; }
                window.focus(&focus, cx);
                if let Some(viewer) = &mut s.lightbox {
                    viewer.panel = Some(ViewerCard { epoch, search: None });
                }
                cx.notify();
            }));
        Some(corner.child(mic).into_any_element())
    }
}
