//! Desktop protocol client and shared application and view state.

pub mod chat;
pub mod connection;
pub mod copy;
pub mod databases;
pub mod desktop;
pub mod disk;
pub mod docker;
mod files;
pub mod health;
pub mod history;
pub mod hosts;
pub mod kube;
pub mod kubehome;
pub mod models;
pub mod network;
pub mod providers;
pub mod resources;
pub mod shots;
pub mod state;

pub use baude_wire as wire;
