//! Baude for the Web: the browser client. It signs in to the Baude server it was served from, reaches the
//! account's hosts through it, and draws client-core's state as real, accessible DOM with Leptos. Its modules
//! carry the same names as the desktop's, so a feature is found by its name in every head.
//! It is only built for the browser (wasm32); natively the crate is empty.
#![cfg(target_arch = "wasm32")]

mod app;
mod askcards;
mod bar;
mod bardialogs;
mod barfilters;
mod bartop;
mod boxdraft;
mod chatview;
mod codebox;
mod composerview;
mod hostfilter;
mod imageviews;
mod inboxask;
mod inboxview;
mod mainmenu;
mod markdownview;
mod outgoing;
mod overlay;
mod picked;
mod rowmenu;
mod server;
mod settings;
mod side_panel;
mod sidebar;
mod signin;
mod split;
mod style;
mod toolcards;
mod transcript;
mod widgets;

use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
