//! A message of yours, its ⟳ beside it: Baude's chats', Meta's, side questions' and Record's Meta's.

use std::time::{Duration, Instant};

use client_core::copy::say;
use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window, div, prelude::FluentBuilder, px, svg,
};
use gpui_kit::ActiveTheme;

/// A message of yours in any conversation (the chat's, Meta's, a side question's), drawn by draw with its ⟳ beside it:
/// just outside the bubble, on its left, level with its last line, shown as the pointer's over the message; pressed,
/// revert. id: the message's own in the window; body: its text's size.
pub fn own_turn(
    id: SharedString,
    body: f32,
    revert: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
    draw: impl FnOnce(AnyElement, &mut Window, &mut App) -> AnyElement,
) -> AnyElement {
    let fade = window.use_keyed_state(id.clone(), cx, |_, _| HoverFade::default());
    let over = fade.read(cx).over;
    let (opacity, moving) = fade.read(cx).sample(Instant::now(), cx.reduce_motion());
    if moving {
        window.request_animation_frame();
    }
    let fg = cx.theme().foreground;
    // (centred on the bubble's last line: its padding at its foot and half a line up (UserTurn.show_revert))
    let foot = (8. + f32::from(window.line_height()) * body / 14. / 2. - 12.).max(0.);
    let button = div()
        .id(SharedString::from(format!("{id}-revert")))
        .size(px(24.))
        .mb(px(foot))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .opacity(opacity)
        // (its icon 12 px in its 24 px round, as the queued messages' ✕ ↑ ⟳ beside it: BaudeInternal#698)
        .child(svg().path("adwaita/view-refresh-symbolic.svg").size(px(12.)).flex_shrink_0().text_color(fg.opacity(0.6)))
        .when(over, |button| {
            button
                .cursor_pointer()
                .hover(|s| s.bg(fg.opacity(0.08)))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("chat_turns.revert", &[])).build(window, cx))
                .on_click(move |_, window, cx| revert(window, cx))
        });
    let item = draw(button.into_any_element(), window, cx);
    div()
        .id(id)
        .w_full()
        .child(item)
        .on_hover(move |over, _, cx| {
            let reduced = cx.reduce_motion();
            fade.update(cx, |fade, cx| {
                fade.set(*over, Instant::now(), reduced);
                cx.notify();
            });
        })
        .into_any_element()
}

/// Keep the current opacity when the pointer reverses direction. GPUI
/// owns this state only while the corresponding message row is rendered.
#[derive(Default)]
struct HoverFade {
    over: bool,
    from: f32,
    start: Option<Instant>,
}

impl HoverFade {
    const DURATION: Duration = Duration::from_millis(150);

    fn sample(&self, now: Instant, reduced: bool) -> (f32, bool) {
        let target = if self.over { 1. } else { 0. };
        if !reduced && let Some(start) = self.start {
            let elapsed = now.saturating_duration_since(start);
            if elapsed < Self::DURATION && self.from != target {
                let left = 1. - elapsed.as_secs_f32() / Self::DURATION.as_secs_f32();
                return (target + (self.from - target) * left * left, true);
            }
        }
        (target, false)
    }

    fn set(&mut self, over: bool, now: Instant, reduced: bool) {
        if self.over != over {
            self.from = self.sample(now, reduced).0;
            self.start = (!reduced).then_some(now);
            self.over = over;
        }
    }
}

#[test]
fn revert_hover_eases_reverses_and_stops() {
    let start = Instant::now();
    let mut fade = HoverFade::default();
    assert_eq!(fade.sample(start, false), (0., false));
    fade.set(true, start, false);
    let half = start + Duration::from_millis(75);
    assert_eq!(fade.sample(half, false), (0.75, true));
    assert_eq!(fade.sample(start + HoverFade::DURATION, false), (1., false));
    fade.set(false, half, false);
    assert_eq!(fade.sample(half, false), (0.75, true));
    assert_eq!(fade.sample(half + Duration::from_millis(75), false), (0.1875, true));
    assert_eq!(fade.sample(half + HoverFade::DURATION, false), (0., false));
    fade.set(true, half, true);
    assert_eq!(fade.sample(half, true), (1., false));
}

