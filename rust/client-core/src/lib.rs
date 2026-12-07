//! Baude's protocol client and shared application and view state, for every frontend: the desktop ones
//! natively, and the web one in WebAssembly.

#[cfg(not(target_arch = "wasm32"))]
pub mod access_rules;
#[cfg(not(target_arch = "wasm32"))]
pub mod app_list;
#[cfg(not(target_arch = "wasm32"))]
pub mod bot_settings;
pub mod chat;
#[cfg(not(target_arch = "wasm32"))]
pub mod codex_relay;
pub mod connection;
pub mod copy;
pub mod databases;
pub mod deps_page;
pub mod desktop;
#[cfg(not(target_arch = "wasm32"))]
pub mod disk;
#[cfg(not(target_arch = "wasm32"))]
pub mod dock;
pub mod docker;
#[cfg(not(target_arch = "wasm32"))]
pub mod feedback;
#[cfg(not(target_arch = "wasm32"))]
mod files;
pub mod health;
pub mod history;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_ask;
pub mod host_filter;
pub mod hosts;
pub mod kube;
pub mod kubehome;
#[cfg(not(target_arch = "wasm32"))]
pub mod main_menu;
#[cfg(not(target_arch = "wasm32"))]
pub mod mesh_versions;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta_settings;
pub mod models;
pub mod network;
pub mod providers;
#[cfg(not(target_arch = "wasm32"))]
pub mod prefs;
pub mod reach;
pub mod resources;
#[cfg(not(target_arch = "wasm32"))]
pub mod record_launch;
#[cfg(not(target_arch = "wasm32"))]
pub mod restart;
pub mod rt;
pub mod shots;
pub mod state;
#[cfg(not(target_arch = "wasm32"))]
pub mod subscriptions;
#[cfg(not(target_arch = "wasm32"))]
pub mod telemetry_events;
pub mod telemetry_page;
#[cfg(not(target_arch = "wasm32"))]
pub mod transcript_report;
pub mod when;

pub use baude_wire as wire;
