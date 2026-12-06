//! Host daemon protocol handling and lifecycle.

mod access;
mod agent;
mod atomic;
mod bot;
mod deps;
mod health;
mod hostsetup;
mod mesh;
mod server;
mod sessions;
mod state;
mod toolnames;
mod themes;
mod track;
mod wording;

pub use baude_wire as wire;
pub use server::{Options, connect, serve};
pub use state::{runtime_dir, widened_path};
