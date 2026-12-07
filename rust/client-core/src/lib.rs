//! Baude's protocol client and shared application and view state, for every frontend: the desktop ones
//! natively, and the web one in WebAssembly.

#[cfg(not(target_arch = "wasm32"))]
pub mod access_rules;
#[cfg(not(target_arch = "wasm32"))]
pub mod app_list;
#[cfg(not(target_arch = "wasm32"))]
pub mod bot_settings;
pub mod botmemory;
pub mod boxdraft;
pub mod chat;
#[cfg(not(target_arch = "wasm32"))]
pub mod codex_relay;
pub mod composer;
pub mod connection;
pub mod copy;
pub mod deps_page;
pub mod desktop;
#[cfg(not(target_arch = "wasm32"))]
pub mod disk;
#[cfg(not(target_arch = "wasm32"))]
pub mod dock;
#[cfg(not(target_arch = "wasm32"))]
pub mod feedback;
#[cfg(not(target_arch = "wasm32"))]
mod files;
pub mod history;
#[cfg(not(target_arch = "wasm32"))]
pub mod host_ask;
pub mod host_filter;
pub mod hosts;
pub mod inbox;
pub mod inboxask;
#[cfg(not(target_arch = "wasm32"))]
pub mod main_menu;
#[cfg(not(target_arch = "wasm32"))]
pub mod mesh_versions;
pub mod meta;
#[cfg(not(target_arch = "wasm32"))]
pub mod meta_settings;
pub mod metaagent;
pub mod metatools;
pub mod models;
pub mod network;
#[cfg(not(target_arch = "wasm32"))]
pub mod prefs;
pub mod reach;
#[cfg(not(target_arch = "wasm32"))]
pub mod record_launch;
#[cfg(not(target_arch = "wasm32"))]
pub mod restart;
pub mod rt;
pub mod state;
#[cfg(not(target_arch = "wasm32"))]
pub mod subscriptions;
#[cfg(not(target_arch = "wasm32"))]
pub mod telemetry_events;
#[cfg(not(target_arch = "wasm32"))]
pub mod telemetry_page;
#[cfg(not(target_arch = "wasm32"))]
pub mod transcript_report;
pub mod when;

pub use baude_wire as wire;
