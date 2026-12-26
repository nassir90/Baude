//! --snapshot for the suite's other apps (Emission, Record): the window drawn a few times a second for a while (what
//! it opens with opened, laid out and measured), then its own frame saved to a PNG and the app quit. Baude's own waits
//! on its ready file instead (shell.rs).

use std::{path::PathBuf, time::Duration};

use gpui::{AnyWindowHandle, AppContext, AsyncApp};

/// How long it's drawn before the shot.
const SETTLE_S: u64 = 6;

/// Where --snapshot's frame goes; and from here on this run opens nothing in another program: a scene clicks links, and
/// one of the web's would come up in the browser of whoever's working there. What starts a program by itself (an editor,
/// Emission, Record) asks client_core::links::kept_in; the system's own opening, by this app or a program it starts,
/// macOS refuses. (On Linux scenes.sh gives a run a screen and a session bus of its own.)
pub fn to(path: String) -> Result<PathBuf, String> {
    client_core::links::keep_in();
    // (its pointer is the scene's, not the machine's)
    gpui_kit::scene::begin();
    stay_awake();
    #[cfg(target_os = "macos")]
    if !keep_in() {
        return Err("--snapshot: macOS wouldn't keep this run from opening links in other apps, so it wasn't started (it may be in another program's sandbox)".into());
    }
    // (till it quits: its window's never on the screen, so macOS would have it all but stop half a minute on, a long
    // scene's clicks with it)
    #[cfg(all(target_os = "macos", feature = "snapshot"))]
    std::mem::forget(crate::emission::Awake::new("its window is being drawn to a file"));
    Ok(path.into())
}

/// The app kept from being slowed as one nobody's looking at, for as long as it runs: its window's never shown, and some
/// 30 seconds on macOS all but stops such an app (App Nap), a scene's own waits with it.
pub fn stay_awake() {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, ns_string};
        let options = NSActivityOptions::UserInitiated | NSActivityOptions::LatencyCritical;
        std::mem::forget(NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, ns_string!("Measuring")));
    }
}

static UNDONE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A scene under way till it's dropped: Baude's shot, which ends the run, waits for it, whatever its wait:MS, so what
/// it finds wrong late is said.
pub struct Undone(());

impl Undone {
    pub fn new() -> Self {
        UNDONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(())
    }

    pub fn any() -> bool {
        UNDONE.load(std::sync::atomic::Ordering::Relaxed) > 0
    }
}

impl Drop for Undone {
    fn drop(&mut self) {
        UNDONE.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(target_os = "macos")]
fn keep_in() -> bool {
    use std::ffi::{c_char, c_int};
    unsafe extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(error: *mut c_char);
        fn sandbox_check(pid: c_int, operation: *const c_char, filter: c_int, ...) -> c_int;
    }
    // SAFETY: C strings that outlive the calls; the error, if there's one, freed once.
    unsafe {
        let mut error = std::ptr::null_mut();
        if sandbox_init(c"(version 1)(allow default)(deny lsopen)".as_ptr(), 0, &mut error) != 0 && !error.is_null() {
            sandbox_free_error(error);
        }
        // (asked, whatever that said: in a sandbox already, it can't be put in another, but may be refused this there too)
        sandbox_check(std::process::id() as c_int, c"lsopen".as_ptr(), 0) == 1
    }
}

/// In a process of its own: a test's can't be let out again.
#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_shots_run_opens_nothing_outside() {
    const INSIDE: &str = "BAUDE_TEST_KEPT_IN";
    if std::env::var_os(INSIDE).is_some() {
        assert!(to("a.png".into()).is_ok());
        // (asked again, still so)
        assert!(keep_in());
        // (Files' thumbnails are still made)
        let dir = tempfile::tempdir().unwrap();
        let picture = dir.path().join("a.png");
        image::RgbImage::from_pixel(64, 40, image::Rgb([0xd9, 0x8a, 0x5b])).save(&picture).unwrap();
        let thumb = client_core::side_panel::files::thumbs::make(picture.to_str().unwrap(), 32).expect("a thumbnail");
        assert_eq!(thumb.width, 32);
        return;
    }
    let me = std::env::current_exe().unwrap();
    let ran = std::process::Command::new(me).args(["a_shots_run_opens_nothing_outside", "--nocapture"]).env(INSIDE, "1").output().unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    // (run there, not only no failure: none by that name passes too)
    assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
}

/// Whether a window opened for a shot stays off the screen (BAUDE_SNAPSHOT_RENDER=1, a Mac): its frames are drawn here
/// and read back, so it needn't come up in front of whoever's working there. (Not on X11, where a window never shown is
/// never drawn: scenes.sh gives it a screen of its own.)
pub fn hidden(shot: bool) -> bool {
    shot && cfg!(target_os = "macos") && std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_some()
}

/// Whether window is the one in front. A shot's always counts as it (--snapshot, BAUDE_SNAPSHOT_RENDER=1): off the screen, on one
/// with no window manager (scenes.sh's Xvfb), or behind the app somebody's using, nothing ever brings it there.
pub fn in_front(window: &gpui::Window) -> bool {
    window.is_window_active() || client_core::links::kept_in().is_some() || std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_some()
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
/// down there), "X:Y" (moved there, the button as it is), "up" (let go of there), "key=r", "key=cmd-f" or "key=shift-enter" (pressed),
/// "wheel=300" (scrolled up by that many pixels where it is, as a touchpad does; -300: down), "clicks=3" (the same by that
/// many clicks of a wheel),
/// "type=Run+the+tests" (written, a + for each space), "wait=2000" (that many ms let go by), "with=cmd" or "with=shift" (held through the steps after it; "with=": none). Of a menu opened, dragged to an item and let go of: "left@80:20 120:90 up".
pub async fn pointer(window: AnyWindowHandle, cx: &mut AsyncApp) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px};
    let steps = std::env::var("BAUDE_POINTER").unwrap_or_default();
    fn place(s: &str) -> Option<gpui::Point<gpui::Pixels>> {
        let (x, y) = s.split_once(':')?;
        Some(point(px(x.parse().ok()?), px(y.parse().ok()?)))
    }
    let (mut at, mut held) = (point(px(0.), px(0.)), None);
    let mut modifiers = Modifiers::default();
    // (all of it: what's animating asks for its next frame, which none comes for in a window drawn by hand)
    let drawn = |_: gpui::AnyView, window: &mut gpui::Window, cx: &mut gpui::App| {
        window.refresh();
        window.draw(cx).clear(cx);
    };
    for step in steps.split_whitespace() {
        if let Some(held) = step.strip_prefix("with=") {
            modifiers = Modifiers { platform: held.contains("cmd"), shift: held.contains("shift"), ..Default::default() };
            continue;
        }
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
            // (let go of too: a button's pressed by Enter as it comes up)
            vec![PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: self::key(window, key, cx) })]
        } else if let Some(by) = step.strip_prefix("wheel=").and_then(|by| by.parse().ok()) {
            let delta = gpui::ScrollDelta::Pixels(point(px(0.), px(by)));
            vec![PlatformInput::Scroll(gpui::ScrollEvent { position: at, delta, modifiers, ..Default::default() })]
        } else if let Some(by) = step.strip_prefix("clicks=").and_then(|by| by.parse().ok()) {
            let delta = gpui::ScrollDelta::Lines(point(0., by));
            vec![PlatformInput::Scroll(gpui::ScrollEvent { position: at, delta, modifiers, ..Default::default() })]
        } else if let Some(words) = step.strip_prefix("type=") {
            typed(window, &words.replace('+', " "), cx);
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

/// A key pressed, as BAUDE_POINTER names it ("cmd-shift-z"), and which it was.
pub(crate) fn key(window: AnyWindowHandle, key: &str, cx: &mut AsyncApp) -> gpui::Keystroke {
    use gpui::{Keystroke, Modifiers};
    let (platform, key) = key.strip_prefix("cmd-").map_or((false, key), |key| (true, key));
    let (shift, key) = key.strip_prefix("shift-").map_or((false, key), |key| (true, key));
    let key_char = (!platform && key.chars().count() == 1).then(|| key.to_owned());
    let key = Keystroke { key: key.to_owned(), key_char, modifiers: Modifiers { platform, shift, ..Default::default() } };
    let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key.clone(), cx));
    key
}

/// Words written, a key for each letter.
pub(crate) fn typed(window: AnyWindowHandle, words: &str, cx: &mut AsyncApp) {
    for c in words.chars() {
        let key = if c == ' ' { "space".to_owned() } else { c.to_lowercase().to_string() };
        let key = gpui::Keystroke { key, key_char: Some(c.to_string()), modifiers: Default::default() };
        let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx));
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
