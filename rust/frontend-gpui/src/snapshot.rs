//! --snapshot for the suite's other apps (Emission, Record): the window drawn a few times a second for a while (what
//! it opens with opened, laid out and measured), then its own frame saved to a PNG and the app quit. Baude's own waits
//! on its ready file instead (shell.rs).

use std::{path::PathBuf, time::Duration};

use gpui::{AnyWindowHandle, AppContext, AsyncApp};

/// How long it's drawn before the shot.
const SETTLE_S: u64 = 6;

/// Whether a window opened for a shot stays off the screen (BAUDE_SNAPSHOT_RENDER=1, a Mac): its frames are drawn here
/// and read back, so it needn't come up in front of whoever's working there. (Not on X11, where a window never shown is
/// never drawn: scenes.sh gives it a screen of its own.)
pub fn hidden(shot: bool) -> bool {
    shot && cfg!(target_os = "macos") && std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_some()
}

/// Whether window is the one in front. A shot's always counts as it (BAUDE_SNAPSHOT_RENDER=1): off the screen, or on one
/// with no window manager (scenes.sh's Xvfb), nothing ever brings it there.
pub fn in_front(window: &gpui::Window) -> bool {
    window.is_window_active() || std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_some()
}

/// window's frame saved to path once it's settled (app: whose, for what's said if it can't be), then the app quit.
pub fn once_settled(window: AnyWindowHandle, path: PathBuf, app: &'static str, cx: &mut AsyncApp) {
    cx.spawn(async move |cx| {
        for _ in 0..SETTLE_S * 10 {
            let _ = cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx));
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        pointer(window, cx).await;
        presented(cx.background_executor()).await;
        match cx.update_window(window, |_, window, _| image(window)) {
            Ok(Ok(shot)) => {
                if let Err(error) = shot.save(&path) {
                    eprintln!("{app}: --snapshot {}: {error}", path.display());
                }
            }
            Ok(Err(error)) => eprintln!("{app}: --snapshot: {error}"),
            Err(error) => eprintln!("{app}: --snapshot: {error}"),
        }
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

/// BAUDE_POINTER: the mouse and keys used just before the shot, each step drawn: "left@X:Y" or "right@X:Y" (the button
/// down there), "X:Y" (moved there, the button as it is), "up" (let go of there), "key=r", "key=space", "key=cmd-f" or "key=shift-enter" (pressed),
/// "wait=2000" (that many ms let go by). Of a menu opened, dragged to an item and let go of: "left@80:20 120:90 up".
pub async fn pointer(window: AnyWindowHandle, cx: &mut AsyncApp) {
    use gpui::{Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px};
    let steps = std::env::var("BAUDE_POINTER").unwrap_or_default();
    fn place(s: &str) -> Option<gpui::Point<gpui::Pixels>> {
        let (x, y) = s.split_once(':')?;
        Some(point(px(x.parse().ok()?), px(y.parse().ok()?)))
    }
    let (mut at, mut held) = (point(px(0.), px(0.)), None);
    let modifiers = Modifiers::default();
    // (all of it: what's animating asks for its next frame, which none comes for in a window drawn by hand)
    let drawn = |_: gpui::AnyView, window: &mut gpui::Window, cx: &mut gpui::App| {
        window.refresh();
        window.draw(cx).clear(cx);
    };
    for step in steps.split_whitespace() {
        let events = if let Some((button, to)) = step.split_once('@') {
            let button = if button == "right" { MouseButton::Right } else { MouseButton::Left };
            (at, held) = (place(to).unwrap_or(at), Some(button));
            let moved = MouseMoveEvent { position: at, pressed_button: None, modifiers, ..Default::default() };
            let down = MouseDownEvent { button, position: at, modifiers, click_count: 1, first_mouse: false };
            vec![PlatformInput::MouseMove(moved), PlatformInput::MouseDown(down)]
        } else if step == "up" {
            let button = held.take().unwrap_or(MouseButton::Left);
            vec![PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers, click_count: 1 })]
        } else if let Some(key) = step.strip_prefix("key=") {
            let (platform, key) = key.strip_prefix("cmd-").map_or((false, key), |key| (true, key));
            let (shift, key) = key.strip_prefix("shift-").map_or((false, key), |key| (true, key));
            let key_char = if key == "space" { Some(" ".to_owned()) } else { (!platform && key.chars().count() == 1).then(|| key.to_owned()) };
            let key = Keystroke { key: key.to_owned(), key_char, modifiers: Modifiers { platform, shift, ..modifiers } };
            let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx));
            vec![]
        } else if let Some(ms) = step.strip_prefix("wait=").and_then(|ms| ms.parse::<u64>().ok()) {
            for _ in 0..ms / 100 {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let _ = cx.update_window(window, drawn);
            }
            vec![]
        } else {
            at = place(step).unwrap_or(at);
            vec![PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: held, modifiers, ..Default::default() })]
        };
        for event in events {
            let _ = cx.update_window(window, |_, window, cx| window.dispatch_event(event, cx));
        }
        for _ in 0..4 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let _ = cx.update_window(window, drawn);
        }
    }
}

/// Waited for between a frame drawn by hand and image: on Linux it's on screen, where image reads it, only once gpui's
/// timer has put it there (30 times a second for a window that isn't in front); elsewhere image has the one just drawn.
pub async fn presented(executor: &gpui::BackgroundExecutor) {
    if cfg!(target_os = "linux") {
        executor.timer(std::time::Duration::from_millis(150)).await;
    }
}

/// The window's own frame. gpui reads one back only on macOS (and Windows), so on Linux it's asked of the X server,
/// which has what was last put on screen: the window's on a screen of its own there (scenes.sh), nothing over it.
#[cfg(all(feature = "snapshot", not(target_os = "linux")))]
pub fn image(window: &mut gpui::Window) -> gpui::Result<image::RgbaImage> {
    window.render_to_image()
}

#[cfg(all(feature = "snapshot", target_os = "linux"))]
pub fn image(window: &mut gpui::Window) -> gpui::Result<image::RgbaImage> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let id = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Xcb(handle)) => handle.window.get(),
        Ok(RawWindowHandle::Xlib(handle)) => handle.window as u32,
        _ => return Err(std::io::Error::other("--snapshot on Linux needs an X11 window (no WAYLAND_DISPLAY)").into()),
    };
    crate::capture::x11_window(id).ok_or_else(|| std::io::Error::other("the X server gave no picture of the window").into())
}

#[cfg(not(feature = "snapshot"))]
pub fn image(_: &mut gpui::Window) -> gpui::Result<image::RgbaImage> {
    Err(std::io::Error::other("--snapshot needs a build with the snapshot feature").into())
}
