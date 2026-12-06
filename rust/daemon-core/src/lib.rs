//! Host daemon protocol handling and lifecycle.

mod access;
mod agent;
mod atomic;
mod bot;
mod health;
mod hostops;
mod mesh;
mod server;
mod sessions;
mod state;
mod toolnames;
mod themes;
mod track;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
