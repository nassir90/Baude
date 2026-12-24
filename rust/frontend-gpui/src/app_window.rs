//! How the suite's windows open: Baude's, Record's, Emission's and Multiplex's, and those moved out of them.

use gpui::{App, Bounds, Pixels, WindowBounds, WindowDecorations, WindowOptions, point, px, size};

/// Where a window opens: at the size asked for on the command line, in the corner; else at its usual size, in the middle.
pub fn place(asked: Option<(i32, i32)>, usual: (f32, f32), cx: &App) -> Bounds<Pixels> {
    match asked {
        Some((w, h)) => Bounds { origin: point(px(0.), px(0.)), size: size(px(w as f32), px(h as f32)) },
        None => Bounds::centered(None, size(px(usual.0), px(usual.1)), cx),
    }
}

/// A window drawing its own bar (gpui_kit's TitleBar).
pub fn options(bounds: Bounds<Pixels>, app_id: Option<&str>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui_kit::TitleBar::title_bar_options()),
        window_decorations: Some(WindowDecorations::Client),
        app_id: app_id.map(str::to_owned),
        ..Default::default()
    }
}
