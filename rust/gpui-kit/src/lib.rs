use gpui::{App, SharedString};
use std::ops::Deref;

pub mod above;
mod event;
mod geometry;
mod global_state;
mod icon;
mod display_scale;
pub use above::anchored;
pub use display_scale::{icon_pixels, set_display_scale, scaled_code_size};
mod index_path;
mod root;
mod spare_surfaces;
mod styled;
mod title_bar;
mod virtual_list;
pub mod thumbnail;
mod window_border;

pub mod actions;

pub mod animation;
pub mod button;
pub mod checkbox;
pub mod clipboard;
pub mod dialog;
pub mod divider;
pub mod highlighter;
pub mod history;
pub mod in_sight;
pub mod inner_scroll;
pub mod input;
pub mod kbd;
pub mod label;
pub mod list;
pub mod menu;
pub mod motion;
pub mod notification;
pub mod popover;
pub mod press;
pub mod scene;
pub mod scroll;
pub mod sheet;
pub mod skeleton;
pub mod spinner;
pub mod switch;
pub mod text;
pub mod theme;
pub mod tooltip;

#[cfg(feature = "webview")]
pub mod webview;

// re-export
#[cfg(feature = "webview")]
pub use wry;

pub use crate::Disableable;
pub use event::InteractiveElementExt;
pub use geometry::*;
pub use icon::*;
pub use index_path::IndexPath;
pub use input::{Rope, RopeExt, RopeLines};
pub use root::{Root, Tab as FocusNext, TabPrev as FocusPrev, WindowExt, set_root_images};
pub use styled::*;
pub use theme::*;
pub use title_bar::*;
pub use virtual_list::{VirtualList, VirtualListScrollHandle, h_virtual_list, v_virtual_list};
pub use window_border::{WindowBorder, window_border, window_paddings};

rust_i18n::i18n!("locales", fallback = "en");

/// A static key binding's keys with the platform's secondary modifier: ⌘ on macOS, Ctrl elsewhere. gpui 0.3's
/// `KeyBinding::new` panics on `secondary-`, which it only resolves with the host OS (`KeyBinding::load`).
#[macro_export]
macro_rules! secondary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// Initialize the components.
///
/// You must initialize the components at your application's entry point.
pub fn init(cx: &mut App) {
    theme::init(cx);
    global_state::init(cx);
    root::init(cx);
    input::init(cx);
    list::init(cx);
    dialog::init(cx);
    popover::init(cx);
    sheet::init(cx);
    menu::init(cx);
    text::init(cx);
}

#[inline]
pub fn locale() -> impl Deref<Target = str> {
    rust_i18n::locale()
}

#[inline]
pub fn set_locale(locale: &str) {
    rust_i18n::set_locale(locale)
}

#[inline]
pub(crate) fn measure_enable() -> bool {
    std::env::var("ZED_MEASUREMENTS").is_ok() || std::env::var("GPUI_MEASUREMENTS").is_ok()
}

/// Measures the execution time of a function and logs it if `if_` is true.
///
/// And need env `GPUI_MEASUREMENTS=1`
#[inline]
#[track_caller]
pub fn measure_if(name: impl Into<SharedString>, if_: bool, f: impl FnOnce()) {
    if if_ && measure_enable() {
        let measure = Measure::new(name);
        f();
        measure.end();
    } else {
        f();
    }
}

/// Measures the execution time.
#[inline]
#[track_caller]
pub fn measure(name: impl Into<SharedString>, f: impl FnOnce()) {
    measure_if(name, true, f);
}

pub struct Measure {
    name: SharedString,
    start: std::time::Instant,
}

impl Measure {
    #[track_caller]
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            start: std::time::Instant::now(),
        }
    }

    #[track_caller]
    pub fn end(self) {
        let duration = self.start.elapsed();
        tracing::trace!("{} in {:?}", self.name, duration);
    }
}
