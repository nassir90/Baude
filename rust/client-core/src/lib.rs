//! Desktop protocol client and shared application and view state.

pub mod access_rules;
pub mod app_list;
pub mod bot_settings;
pub mod connection;
pub mod codex_relay;
pub mod copy;
pub mod desktop;
pub mod feedback;
pub mod deps_page;
pub mod desktop_gpui;
pub mod disk;
pub mod dock;
mod files;
pub mod host_ask;
pub mod host_filter;
pub mod hosts;
pub mod mesh_versions;
pub mod main_menu;
pub mod meta_settings;
pub mod models;
pub mod network;
pub mod prefs;
pub mod restart;
pub mod state;
pub mod subscriptions;
pub mod telemetry_page;
pub mod transcript_report;
pub mod when;

pub use baude_wire as wire;
