//! Desktop protocol client and shared application and view state.

pub mod connection;
pub mod copy;
pub mod desktop;
pub mod disk;
mod files;
pub mod hosts;
pub mod network;
pub mod state;

pub use baude_wire as wire;
