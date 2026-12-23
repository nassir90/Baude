//! The voice widget (BaudeInternal#667, phase 3): a call shown on its own, over everything, while Baude's window isn't
//! showing it (another app in front, another chat, the window hidden): Baude's rounded square with the call's waves
//! moving in it (the microphone's level while it listens, a steady swell while it speaks, a slow breath while it
//! works), the chat's name and what it's doing, and Mute, Open Baude and End. Dragged anywhere by itself.

use std::time::Instant;

use client_core::copy::say;
use gpui::{
    AnyElement, Hsla, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use super::prefs_kit;

/// The widget's size: its rounded square and what's beside it.
pub(super) const WIDTH: f32 = 248.;
pub(super) const HEIGHT: f32 = 132.;
const CONTROLS: f32 = 76.;
const SQUARE: f32 = 56.;

/// What the call's doing, as the widget says it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
    Listening,
    Dictating,
    Speaking,
    Thinking,
}

/// What the widget draws: the chat's name, what it's doing, how loud the microphone is, whether it's muted.
#[derive(Clone, Debug)]
pub(super) struct Look {
    pub name: String,
    pub state: State,
    pub level: f32,
    pub muted: bool,
    pub caption: String,
}

impl Look {
    /// A scene's: voice-widget:listening | speaking | thinking | muted.
    pub(super) fn scene(which: &str) -> Self {
        let (state, level, muted) = match which {
            "dictating" => (State::Dictating, 0.09, false),
            "speaking" => (State::Speaking, 0., false),
            "thinking" => (State::Thinking, 0., false),
            "muted" => (State::Listening, 0., true),
            _ => (State::Listening, 0.09, false),
        };
        Self { name: "Backstudy Optimisation".into(), state, level, muted,
            caption: if state == State::Dictating { "Please mark the pause and keep the last sentence.".into() } else { String::new() },
        }
    }

    fn said(&self) -> String {
        say(
            match (self.muted, self.state) {
                (true, _) => "voice.widget_muted",
                (false, State::Listening | State::Dictating) => "voice.widget_listening",
                (false, State::Speaking) => "voice.widget_speaking",
                (false, State::Thinking) => "voice.widget_thinking",
            },
            &[],
        )
    }
}

thread_local! {
    static START: Instant = Instant::now();
}

/// The five bars' heights now (px): the microphone's level while it listens, a swell while it speaks, a breath while
/// it works, flat while muted. (The same at a given moment in a scene: its clock stands still.)
fn bars(look: &Look, still: bool) -> [f32; 5] {
    let t = if still { 0.6 } else { START.with(|s| s.elapsed().as_secs_f32()) };
    let mut out = [0f32; 5];
    for (i, h) in out.iter_mut().enumerate() {
        let i = i as f32;
        // (the middle bar tallest, as the logo's waves)
        let shape = 1. - (i - 2.).abs() * 0.18;
        *h = if look.muted {
            6.
        } else {
            match look.state {
                State::Listening | State::Dictating => {
                    let amp = (look.level * 9.).clamp(0.12, 1.);
                    8. + 28. * amp * shape * (0.65 + 0.35 * (t * 9. + i * 1.3).sin())
                }
                State::Speaking => 8. + 28. * shape * (0.55 + 0.45 * (t * 6.5 + i * 1.1).sin().abs()),
                State::Thinking => 8. + 6. * (0.5 + 0.5 * (t * 2.4 + i * 0.8).sin()),
            }
        };
    }
    out
}

/// What the widget's buttons do, on the window whose call it is.
pub(super) trait Act: 'static {
    fn mute(&self, cx: &mut gpui::App);
    fn open(&self, cx: &mut gpui::App);
    fn end(&self, cx: &mut gpui::App);
}

/// The widget: its rounded square of waves, the chat's name and state, and its buttons (acts: what they do; a scene's
/// draws them doing nothing).
pub(super) fn card(look: &Look, theme: &gpui_kit::Theme, still: bool, acts: Option<std::rc::Rc<dyn Act>>) -> gpui::Stateful<gpui::Div> {
    let accent = theme.primary;
    let ink: Hsla = if look.muted { theme.muted_foreground } else { accent };
    let waves = div()
        .size(px(SQUARE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        // (Baude's rounded square: its logos' corners)
        .rounded(px(SQUARE * 0.3))
        .bg(ink.opacity(0.16))
        .when(look.state == State::Dictating, |el| {
            let strength = (look.level * 10.).clamp(0., 1.);
            el.bg(ink.opacity(0.14 + strength * 0.16))
                .child(prefs_kit::icon("adwaita/audio-input-microphone-symbolic.svg", 30.).text_color(ink))
        })
        .when(look.state != State::Dictating, |el| {
            el.children(bars(look, still).into_iter().map(|h| div().w(px(4.)).h(px(h)).rounded_full().bg(ink)))
        });
    let button = |id: &'static str, icon: &'static str, tip: String, tint: Hsla, on: bool| {
        div()
            .id(id)
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .when(on, |el| el.bg(tint.opacity(0.18)))
            .hover(|s| s.bg(tint.opacity(0.22)))
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            .child(prefs_kit::icon(icon, 16.).text_color(tint))
    };
    let (a1, a2, a3) = (acts.clone(), acts.clone(), acts);
    let mute = button(
        "voice-widget-mute",
        "adwaita/audio-input-microphone-symbolic.svg",
        say(if look.muted { "voice.widget_unmute" } else { "voice.widget_mute" }, &[]),
        if look.muted { theme.danger } else { theme.foreground.opacity(0.75) },
        look.muted,
    )
    .when_some(a1, |el, a| el.on_click(move |_, _, cx| a.mute(cx)));
    let open = button("voice-widget-open", "baude/baude-app-baude-symbolic.svg", say("voice.widget_open", &[]), theme.foreground.opacity(0.75), false)
        .when_some(a2, |el, a| el.on_click(move |_, _, cx| a.open(cx)));
    let end = button("voice-widget-end", "adwaita/window-close-symbolic.svg", say("voice.stop_tip", &[]), theme.danger, true)
        .when_some(a3, |el, a| el.on_click(move |_, _, cx| a.end(cx)));
    div()
        .id("voice-widget")
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .flex().flex_col().justify_end().gap(px(6.))
        .when(!look.caption.is_empty(), |el| {
            el.child(div().w_full().rounded(px(12.)).bg(theme.popover)
                .border_1().border_color(theme.border).px(px(10.)).py(px(6.))
                .text_color(theme.popover_foreground).text_sm().line_height(px(17.))
                .child(caption_tail(look.caption.clone(), px(34.))))
        })
        .child(div().w_full().h(px(CONTROLS)).flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .rounded(px(22.))
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .text_color(theme.popover_foreground)
        .child(waves)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).truncate().child(look.name.clone()))
                        .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(look.said())),
                )
                .child(div().flex().gap(px(2.)).child(mute).child(open).child(end)),
        ))
}

/// Keep live captions separate from editable text and always show the newest lines.
pub(super) fn caption_tail(text: String, limit: gpui::Pixels) -> gpui::Div {
    div().w_full().max_h(limit).overflow_hidden().flex().flex_col().justify_end()
        .child(div().w_full().flex_none().child(text))
}

/// The card as an element (a scene's, drawn over the window's corner).
pub(super) fn scene_card(which: &str, theme: &gpui_kit::Theme) -> AnyElement {
    div()
        .absolute()
        .top(px(56.))
        .right(px(18.))
        .child(card(&Look::scene(which), theme, true, None))
        .into_any_element()
}
