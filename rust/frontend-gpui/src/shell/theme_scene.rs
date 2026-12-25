//! `theme-live:A,B,…` (BaudeInternal#722): each theme named picked in turn in Settings' own Theme list, by what it's
//! called there, as a person does, the app running all the while. The window is drawn beside the snapshot once each
//! is on: with Settings still open (its name and -N-NAME-settings), and closed (-N-NAME). None named: closed only, as the
//! app started, to hold the others against.

use std::time::Duration;

use gpui::{AsyncWindowContext, Context, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window};

use super::Shell;

/// Where the pictures go, less .png.
fn to() -> String {
    std::env::var("BAUDE_THEME_SHOTS").expect("BAUDE_THEME_SHOTS: where the pictures go, less .png")
}

async fn drawn(cx: &mut AsyncWindowContext, ms: u64) {
    for _ in 0..ms / 50 {
        cx.background_executor().timer(Duration::from_millis(50)).await;
        let _ = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

async fn press(owner: &gpui::WeakEntity<Shell>, cx: &mut AsyncWindowContext, name: &str) {
    for _ in 0..200 {
        gpui_kit::scene::forget_places();
        drawn(cx, 100).await;
        let Some(at) = cx.update(|window, _| gpui_kit::scene::place(name, window)).ok().flatten() else { continue };
        // (below what of Settings shows: scrolled to, as by a person)
        let height = cx.update(|window, _| window.viewport_size().height).unwrap();
        if name.starts_with("drop-") && at.bottom() > height - gpui::px(120.) {
            let _ = owner.update(cx, |s, _| {
                let scroll = &s.area.pages.place.scroll;
                let now = scroll.offset();
                scroll.set_offset(gpui::point(now.x, now.y - gpui::px(120.)));
            });
            continue;
        }
        let (position, modifiers) = (at.center(), Modifiers::default());
        for event in [
            PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }),
            PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false }),
            PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 }),
        ] {
            let _ = cx.update(|window, cx| window.dispatch_event(event, cx));
            drawn(cx, 100).await;
        }
        // (away from it, so nothing's lit under the pointer in the picture)
        let away = MouseMoveEvent { position: gpui::point(gpui::px(-1.), gpui::px(-1.)), pressed_button: None, modifiers };
        let _ = cx.update(|window, cx| window.dispatch_event(PlatformInput::MouseMove(away), cx));
        return;
    }
    shot(format!("{}-lost.png", to()), cx);
    let listed = owner.update(cx, |s, _| (s.area.drop.clone(), s.area.themes.as_ref().map(|t| t.themes.iter().flatten().count()))).unwrap();
    panic!("theme-live: nothing called {name} in the window; its list open and themes: {listed:?}");
}

fn shot(to: String, cx: &mut AsyncWindowContext) {
    let image = cx.update(|window, _| frontend_gpui::snapshot::image(window));
    match image {
        Ok(Ok(image)) => image.save(&to).unwrap_or_else(|e| panic!("{to}: {e}")),
        Ok(Err(e)) => panic!("{to}: {e}"),
        Err(e) => panic!("{to}: {e}"),
    }
}

impl Shell {
    pub(super) fn scene_theme_live(&mut self, themes: String, window: &mut Window, cx: &mut Context<Self>) {
        let to = to();
        cx.spawn_in(window, async move |owner, cx| {
            let _undone = frontend_gpui::snapshot::Undone::new();
            drawn(cx, 6000).await;
            if themes.is_empty() {
                return shot(format!("{to}.png"), cx);
            }
            for (n, theme) in themes.split(',').enumerate() {
                let _ = owner.update_in(cx, |s, window, cx| s.open_settings(None, window, cx));
                press(&owner, cx, "drop-theme").await;
                press(&owner, cx, &format!("opt-theme-{theme}")).await;
                drawn(cx, 3000).await;
                shot(format!("{to}-{n}-{theme}-settings.png"), cx);
                let _ = owner.update(cx, |s, cx| {
                    s.area.overlays.clear();
                    cx.notify();
                });
                drawn(cx, 3000).await;
                let (said, failed) = owner.update(cx, |s, _| (s.package.name.clone(), s.failure.clone())).unwrap();
                eprintln!("theme-live {n} {theme}: {said} on, {failed:?}");
                shot(format!("{to}-{n}-{theme}.png"), cx);
            }
        })
        .detach();
    }
}
