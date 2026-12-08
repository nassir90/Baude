//! Desktop protocol client and shared application and view state.

pub mod access_rules;
pub mod app_list;
pub mod bot_settings;
pub mod chat;
pub mod codex_relay;
pub mod connection;
pub mod copy;
pub mod deps_page;
pub mod desktop;
pub mod disk;
pub mod dock;
pub mod feedback;
mod files;
pub mod history;
pub mod host_ask;
pub mod host_filter;
pub mod hosts;
pub mod main_menu;
pub mod mesh_versions;
pub mod meta_settings;
pub mod models;
pub mod network;
pub mod prefs;
pub mod record_launch;
pub mod restart;
pub mod state;
pub mod subscriptions;
pub mod telemetry_events;
pub mod telemetry_page;
pub mod transcript_report;
pub mod when;

pub use baude_wire as wire;
