//! Desktop protocol client and shared application and view state.

pub mod chat;
pub mod connection;
pub mod copy;
pub mod desktop;
pub mod disk;
pub mod emission;
pub mod fonts;
mod files;
pub mod glow;
pub mod history;
pub mod hosts;
pub mod lines;
pub mod models;
pub mod network;
pub mod state;
pub mod terminal;
pub mod themes;

pub use baude_wire as wire;
pub mod record;
