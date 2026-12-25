//! Emission, Baude's browser, without a toolkit: addresses ([`address`]), profiles ([`profiles`]), history
//! ([`history`]), the page script every browser runs ([`page`]), and what a Bot's browser tools ask of a window
//! ([`control`]). gtk-rs draws its pages with WebKitGTK 6 (webkit6), GPUI with wry (WKWebView, WebView2, WebKitGTK).

pub mod address;
#[cfg(not(target_arch = "wasm32"))]
pub mod control;
#[cfg(not(target_arch = "wasm32"))]
pub mod history;
#[cfg(not(target_arch = "wasm32"))]
pub mod page;
#[cfg(not(target_arch = "wasm32"))]
pub mod profiles;
#[cfg(not(target_arch = "wasm32"))]
pub mod protocol;
#[cfg(not(target_arch = "wasm32"))]
pub mod watch;

pub const ICON: &str = "emission";
pub const APP_ID: &str = "dev.baude.Emission";
/// Each page's title, address, progress, back and forward read this often, on every engine.
pub const POLL_MS: u64 = 200;
/// An Emission started for a Bot: gone after this long without a request.
pub const AGENT_IDLE_S: u64 = 30 * 60;

#[cfg(not(target_arch = "wasm32"))]
pub mod route;
#[cfg(not(target_arch = "wasm32"))]
pub mod passwords;

#[cfg(not(target_arch = "wasm32"))]
pub mod import;

#[cfg(not(target_arch = "wasm32"))]
pub mod storage;
#[cfg(not(target_arch = "wasm32"))]
mod import_crypto;

#[cfg(not(target_arch = "wasm32"))]
pub mod credentials;
