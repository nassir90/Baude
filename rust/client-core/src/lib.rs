//! Desktop protocol client and shared application and view state.

pub mod chat;
pub mod chat_chrome;
pub mod composer;
pub mod connection;
pub mod copy;
pub mod desktop;
pub mod disk;
mod files;
pub mod format;
pub mod glossary;
pub mod history;
pub mod hosts;
pub mod model_menus;
pub mod models;
pub mod network;
pub mod state;
pub mod transcript;

pub use baude_wire as wire;
