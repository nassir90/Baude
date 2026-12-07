//! Emission, Baude's browser, without a toolkit: addresses ([`address`]), profiles ([`profiles`]), history
//! ([`history`]), the page script every browser runs ([`page`]), and what a Bot's browser tools ask of a window
//! ([`control`]). gtk-rs draws its pages with WebKitGTK 6 (webkit6), GPUI with wry (WKWebView, WebView2, WebKitGTK).

pub mod address;
pub mod control;
pub mod history;
pub mod page;
pub mod profiles;

pub const APP_ID: &str = "dev.baude.Emission";
