//! Baude for the Web: the browser client. It signs in to the Baude server it was served from, reaches the
//! account's hosts through it, and draws client-core's state as real, accessible DOM with Leptos. Its modules
//! carry the same names as the desktop's (Python and Rust), so a feature is found by its name in every head.

mod app;
mod chatview;
mod mainmenu;
mod markdownview;
mod server;
mod sidebar;
mod signin;
mod style;
mod toolcards;
mod widgets;

use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
