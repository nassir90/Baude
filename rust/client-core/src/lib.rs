//! Baude's protocol client and shared application and view state, for every frontend: the desktop ones
//! natively, and the web one in WebAssembly.

pub mod botmemory;
pub mod boxdraft;
pub mod chat;
pub mod composer;
pub mod connection;
pub mod copy;
pub mod desktop;
#[cfg(not(target_arch = "wasm32"))]
pub mod disk;
#[cfg(not(target_arch = "wasm32"))]
mod files;
pub mod history;
pub mod hosts;
pub mod inbox;
pub mod inboxask;
pub mod models;
pub mod network;
pub mod reach;
pub mod rt;
pub mod state;

pub use baude_wire as wire;
