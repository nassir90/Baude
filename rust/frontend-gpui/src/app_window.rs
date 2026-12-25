//! How the suite's windows open: Baude's, Record's, Emission's and Multiplex's, and those moved out of them.

use std::time::Duration;

use client_core::restart::{Place, placed};
use gpui::{AnyWindowHandle, App, Bounds, Pixels, Window, WindowBounds, WindowDecorations, WindowOptions, point, px, size};

/// The app each of the suite's programs runs as. A test's, scene's, render's or bench's (client_core::dock::kept_off)
/// is one with no tile on macOS's Dock and no menu bar, from its start: it can still open windows.
pub fn application() -> gpui::Application {
    // (macOS only: elsewhere Headless has no windows at all)
    if cfg!(target_os = "macos") && client_core::dock::kept_off() {
        return gpui_platform::application().with_windowing(gpui::WindowingRequest::Headless);
    }
    gpui_platform::application()
}

/// The app made the one in front. Never a test's (client_core::dock::kept_off).
pub fn activate(cx: &App) {
    if !client_core::dock::kept_off() {
        cx.activate(true);
    }
}

/// The app and this window of it brought in front of the others. Never a test's.
pub fn to_front(window: impl Into<AnyWindowHandle>, cx: &mut App) {
    if client_core::dock::kept_off() {
        return;
    }
    activate(cx);
    among_ours(window, cx);
}

/// This window brought in front of the app's others, the app left where it is. Never a test's.
pub fn among_ours(window: impl Into<AnyWindowHandle>, cx: &mut App) {
    if !client_core::dock::kept_off() {
        let _ = window.into().update(cx, |_, window, _| window.activate_window());
    }
}

/// Where a window opens: at the size asked for on the command line, in the corner; else at its usual size, in the middle.
pub fn place(asked: Option<(i32, i32)>, usual: (f32, f32), cx: &App) -> Bounds<Pixels> {
    match asked {
        Some((w, h)) => Bounds { origin: point(px(0.), px(0.)), size: size(px(w as f32), px(h as f32)) },
        None => Bounds::centered(None, size(px(usual.0), px(usual.1)), cx),
    }
}

/// A window's place as a restart keeps it: its size and top-left (the main screen's top-left, y down: gpui's window
/// points), and whether it's maximized or full screen (BaudeInternal#708).
pub fn kept(window: &Window) -> Place {
    // (full screen: the bounds it comes out to; zoomed, as gpui 0.3's macOS window says only by is_maximized (its
    // window_bounds is Windowed then): its zoomed bounds, the size it had before not told)
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Fullscreen(b) | WindowBounds::Maximized(b) => (b, true),
        WindowBounds::Windowed(b) => (b, window.is_maximized()),
    };
    let n = |p: Pixels| f32::from(p) as i32;
    Place { size: Some((n(b.size.width), n(b.size.height))), position: Some((n(b.origin.x), n(b.origin.y))), maximized }
}

/// Where a window a restart kept opens again: at its kept top-left if its title bar's on the main screen
/// (client_core::restart::placed), else where `fallback` (centred, or stepped from the first) puts it; at its kept
/// size; maximized if it was.
pub fn restored(kept: &Place, fallback: Bounds<Pixels>, cx: &App) -> WindowBounds {
    // (the main screen only: gpui 0.3 tells no display's place among the others (every origin 0, 0 on macOS), and
    // opens a window on the main screen; one kept on another screen comes back centred on this one, never off screen)
    let displays: Vec<(i32, i32, i32, i32)> = cx
        .primary_display()
        .map(|d| {
            let b = d.bounds();
            (0, 0, f32::from(b.size.width) as i32, f32::from(b.size.height) as i32)
        })
        .into_iter()
        .collect();
    let mut bounds = fallback;
    if let Some((w, h)) = kept.size {
        bounds.size = size(px(w as f32), px(h as f32));
    }
    if let Some((x, y)) = placed(kept, &displays) {
        bounds.origin = point(px(x as f32), px(y as f32));
    }
    if kept.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }
}

/// A window drawing its own bar (gpui_kit's TitleBar).
pub fn options(bounds: Bounds<Pixels>, app_id: Option<&str>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui_kit::TitleBar::title_bar_options()),
        window_decorations: Some(WindowDecorations::Client),
        app_id: app_id.map(str::to_owned),
        focus: !client_core::dock::kept_off(),
        ..Default::default()
    }
}

/// How long this thread's been at work since it started.
#[cfg(unix)]
pub fn worked() -> Duration {
    let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: a clock every Unix here has, written into a value of ours.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
    Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
}
#[cfg(not(unix))]
pub fn worked() -> Duration {
    Duration::ZERO
}

/// Each of the suite's programs is made by application, so none started by a test gets a tile on the Dock.
#[cfg(test)]
#[test]
fn every_app_is_made_here() {
    fn sources(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }
    let rust = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = vec![];
    for app in ["frontend-gpui", "record", "multiplex", "emission"] {
        sources(&rust.join(app).join("src"), &mut files);
    }
    let made = concat!("gpui_platform::", "application()");
    let made_in: Vec<_> = files.iter().filter(|f| std::fs::read_to_string(f).unwrap().contains(made)).collect();
    assert_eq!(made_in, [&rust.join("frontend-gpui/src/app_window.rs")]);
}
