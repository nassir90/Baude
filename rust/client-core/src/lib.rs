//! Desktop protocol client and shared application and view state.

pub mod chat;
pub mod connection;
pub mod copy;
pub mod desktop;
pub mod disk;
pub mod docs;
mod files;
pub mod history;
pub mod hosts;
pub mod markdown_page;
pub mod models;
pub mod network;
pub mod review;
pub mod side_panel;
pub mod state;

pub use baude_wire as wire;
