//! Emission's window in gtk-rs (emissionwindow.Window), as a library: its tabs of pages on WebKitGTK 6.0 (WKWebView on
//! macOS), its profile (its lock, its socket, its tabs as it left them), and the requests its profile's socket brings
//! (Control's: a Bot's tools'). The Emission app opens it in a window of its own; Baude opens a Bot's in its own
//! process (hosted: the Browser page shows its pages themselves, nothing streamed), as emission.py's Here did.

mod chrome;
mod engine;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod web;
#[cfg(target_os = "linux")]
mod web;
mod window;
#[cfg(target_os = "linux")]
mod xtest;

pub use window::{Decor, Window};
/// A Bot's browser kept off everyone's screen (macOS: before GTK starts).
#[cfg(target_os = "macos")]
pub use web::stay_offscreen;

/// What a window's opened for: its first address, its profile (by name), whether it's a Bot's (for its tools: out of
/// sight, gone when idle), and its size.
#[derive(Clone, Debug, Default)]
pub struct Open {
    pub url: Option<String>,
    pub profile: String,
    pub agent: bool,
    pub size: Option<(i32, i32)>,
}
