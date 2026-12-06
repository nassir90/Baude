//! Desktop protocol client and shared application and view state.

pub mod connection;
pub mod app_list;
pub mod copy;
pub mod desktop;
pub mod desktop_gpui;
pub mod disk;
mod files;
pub mod host_ask;
pub mod hosts;
pub mod models;
pub mod network;
pub mod prefs;
pub mod state;

pub use baude_wire as wire;
