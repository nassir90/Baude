//! Host daemon protocol handling and lifecycle.

mod access;
mod agent;
mod atomic;
mod bot;
mod health;
mod mesh;
mod server;
mod sessions;
mod state;
mod toolnames;
mod track;
#[allow(dead_code)] // (till a port says its copy)
mod wording;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
