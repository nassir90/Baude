//! Desktop protocol client and shared application and view state.

pub mod chat;
pub mod connection;
pub mod markdown_page;
pub mod review;
pub mod copy;
pub mod desktop;
pub mod docs;
pub mod disk;
mod files;
pub mod history;
pub mod hosts;
pub mod models;
pub mod network;
pub mod side_panel;
pub mod state;

pub use baude_wire as wire;
