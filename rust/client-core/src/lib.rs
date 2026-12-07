//! Desktop protocol client and shared application and view state.

pub mod chat;
pub mod attachments;
pub mod banner;
pub mod compose;
pub mod connection;
pub mod copy;
pub mod desktop;
pub mod disk;
pub mod feedback;
mod files;
pub mod history;
pub mod hosts;
pub mod inbox;
pub mod meshcard;
pub mod models;
pub mod meta;
pub mod network;
pub mod notify;
pub mod pictures;
pub mod shared;
pub mod state;
pub mod toolnames;
pub mod when;

pub use baude_wire as wire;
