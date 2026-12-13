//! Emission's window in gtk-rs (emissionwindow.Window), as a library: its tabs of pages on WebKitGTK 6.0 (WKWebView on
//! macOS), its profile (its lock, its socket, its tabs as it left them), and the requests its profile's socket brings
//! (Control's: a Bot's tools'). The Emission app opens it in a window of its own; Baude opens a Bot's in its own
//! process (hosted: the Browser page shows its pages themselves, nothing streamed), as emission.py's Here did.

// (its browser on macOS and Linux, WebKit's; its host list, plain GTK, everywhere: Windows has no WebKit to drive)
#[cfg(all(feature = "gtk", not(windows)))]
mod chrome;
#[cfg(feature = "gtk")]
pub mod host_list;
#[cfg(all(feature = "gtk", not(windows)))]
mod engine;
#[cfg(all(feature = "gtk", target_os = "macos"))]
#[path = "mac.rs"]
mod web;
#[cfg(all(feature = "gtk", target_os = "linux"))]
mod web;
#[cfg(all(feature = "gtk", not(windows)))]
mod window;
#[cfg(all(feature = "gtk", target_os = "linux"))]
mod xtest;

#[cfg(all(feature = "gtk", not(windows)))]
pub use window::{Decor, Window};
/// A Bot's browser kept off everyone's screen (macOS: before GTK starts).
#[cfg(all(feature = "gtk", target_os = "macos"))]
pub use web::{stay_offscreen,snapshot_window,float_above,keys_to_gtk};

/// What a window's opened for: its first address, its profile (by name), whether it's a Bot's (for its tools: out of
/// sight, gone when idle), and its size.
#[derive(Clone, Debug, Default)]
pub struct Open {
    pub url: Option<String>,
    pub profile: String,
    pub agent: bool,
    pub size: Option<(i32, i32)>,
    /// In another app's process (Baude's): not that app's window (it'd keep it running, be among its windows), no
    /// keys of its own, never quitting it (Window::host).
    pub hosted: bool,
}
