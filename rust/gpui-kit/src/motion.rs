//! The system's reduce-motion setting (macOS's Reduce motion, Windows' Animation effects off, GNOME's Animations
//! off), read here and nowhere else, and told to gpui (App::set_reduce_motion). gpui's own animations ask it by
//! themselves; anything moved by hand asks cx.reduce_motion() before it moves.

use gpui::{App, Context, Global, Window};

/// Set once an app has asked for the system's setting: a test's windows have none, whatever its machine's says.
struct Followed;

impl Global for Followed {}

/// The system's setting taken now, and again whenever one of the app's windows comes to the front (it's changed in
/// another app). For an app's start.
pub fn follow(cx: &mut App) {
    cx.set_global(Followed);
    take(cx);
}

/// (each window's root: the setting looked at again as the window comes to the front)
pub(crate) fn watch<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    if cx.has_global::<Followed>() {
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                take(cx);
            }
        })
        .detach();
    }
}

fn take(cx: &mut App) {
    if let Some(reduced) = given(std::env::var("BAUDE_REDUCE_MOTION").ok().as_deref()) {
        return cx.set_reduce_motion(reduced);
    }
    // (asked of a program on Linux: off the window's thread)
    #[cfg(not(any(target_os = "macos", windows)))]
    cx.spawn(async move |cx| {
        let reduced = cx.background_executor().spawn(async { system() }).await;
        cx.update(|cx| cx.set_reduce_motion(reduced));
    })
    .detach();
    #[cfg(any(target_os = "macos", windows))]
    cx.set_reduce_motion(system());
}

/// BAUDE_REDUCE_MOTION: 1 or 0 in place of the system's, for a scene to draw either way on any machine.
fn given(said: Option<&str>) -> Option<bool> {
    match said? {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn system() -> bool {
    use objc2::{class, msg_send, runtime::AnyObject};
    // SAFETY: AppKit's shared workspace, kept by AppKit for as long as the app runs, and a property with no arguments
    // that says a BOOL (macOS 10.12 on).
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        !workspace.is_null() && msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    }
}

#[cfg(windows)]
fn system() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut animates: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL where it's pointed.
    let said = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animates).cast(), 0) };
    said != 0 && animates == 0
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "false")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_scene_may_say_it_in_place_of_the_system() {
        assert_eq!(super::given(Some("1")), Some(true));
        assert_eq!(super::given(Some("0")), Some(false));
        assert_eq!(super::given(Some("")), None);
        assert_eq!(super::given(None), None);
    }
}
