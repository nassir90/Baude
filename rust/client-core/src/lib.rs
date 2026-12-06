//! Desktop protocol client and shared application and view state.

pub mod app_list;
pub mod connection;
pub mod copy;
pub mod desktop;
pub mod desktop_gpui;
pub mod disk;
mod files;
pub mod host_ask;
pub mod host_filter;
pub mod hosts;
pub mod models;
pub mod network;
pub mod prefs;
pub mod state;
pub mod subscriptions;
pub mod when;

pub use baude_wire as wire;
